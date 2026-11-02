//! Local font library. Font bytes are copied, never installed into the OS.
use super::{app_settings, invalid, now, Backend, Result, ServiceError};
use crate::domain::protocol::ErrorCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const KEY: &str = "fonts.library";
pub const LIMIT: u64 = 128 * 1024 * 1024;
const MAX_FONTS: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FontEntry {
    pub id: String,
    pub name: String,
    pub family: String,
    pub filename: String,
    pub format: String,
    pub weight: u16,
    pub weight_range: Option<[u16; 2]>,
    pub size_bytes: u64,
    pub imported_at: String,
}
#[derive(Deserialize)]
pub struct ImportFontRequest {
    pub path: String,
}
#[derive(Deserialize)]
pub struct DeleteFontRequest {
    pub id: String,
    pub confirmed: bool,
}
#[derive(Serialize)]
pub struct DeleteFontResult {
    pub fonts: Vec<FontEntry>,
    pub typography: app_settings::Typography,
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn valid_filename(value: &str) -> bool {
    value
        .rsplit_once('.')
        .is_some_and(|(id, ext)| valid_id(id) && ["ttf", "otf"].contains(&ext))
}
pub fn list(b: &Backend) -> Result<Vec<FontEntry>> {
    Ok(b.database()?.setting(KEY)?.unwrap_or_default())
}
pub fn directory(b: &Backend) -> Result<PathBuf> {
    let dir = b.data_directory.join("fonts");
    fs::create_dir_all(&dir)
        .map_err(|_| invalid("无法创建字体目录，请检查软件数据目录的权限。"))?;
    let resolved = dir
        .canonicalize()
        .map_err(|_| invalid("字体目录不可访问。"))?;
    if resolved.parent() != Some(b.data_directory.as_path()) {
        return Err(invalid("字体目录不能指向软件数据目录以外的位置。"));
    }
    Ok(resolved)
}
fn font_name(face: &ttf_parser::Face<'_>, ids: &[u16], fallback: &str) -> String {
    for id in ids {
        let mut names = face
            .names()
            .into_iter()
            .filter(|n| n.name_id == *id)
            .collect::<Vec<_>>();
        names.sort_by_key(|n| match n.language_id {
            0x0804 => 0,
            0x0409 => 1,
            _ => 2,
        });
        if let Some(name) = names
            .into_iter()
            .filter_map(|n| n.to_string())
            .find(|s| !s.trim().is_empty())
        {
            return name.chars().filter(|c| !c.is_control()).take(120).collect();
        }
    }
    fallback
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect()
}
fn checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}
// Collections are exported as independent SFNT files, so every face can be
// selected and web runtimes do not need to understand a collection index.
fn standalone(face: &ttf_parser::Face<'_>) -> Result<Vec<u8>> {
    let raw = face.raw_face();
    let records = raw.table_records.into_iter().collect::<Vec<_>>();
    let count = records.len();
    if count == 0 || count > 4095 {
        return Err(invalid("字体表结构无效。"));
    }
    let mut out = vec![0u8; 12 + count * 16];
    let cff = raw.table(ttf_parser::Tag::from_bytes(b"CFF ")).is_some()
        || raw.table(ttf_parser::Tag::from_bytes(b"CFF2")).is_some();
    out[..4].copy_from_slice(if cff { b"OTTO" } else { b"\0\x01\0\0" });
    out[4..6].copy_from_slice(&(count as u16).to_be_bytes());
    let power = 1usize << count.ilog2();
    out[6..8].copy_from_slice(&((power * 16) as u16).to_be_bytes());
    out[8..10].copy_from_slice(&(count.ilog2() as u16).to_be_bytes());
    out[10..12].copy_from_slice(&(((count - power) * 16) as u16).to_be_bytes());
    let mut head = None;
    for (i, record) in records.into_iter().enumerate() {
        let data = raw
            .table(record.tag)
            .ok_or_else(|| invalid("字体数据不完整。"))?;
        let start = out.len();
        out.extend_from_slice(data);
        if record.tag == ttf_parser::Tag::from_bytes(b"head") {
            if data.len() < 12 {
                return Err(invalid("字体头部不完整。"));
            }
            out[start + 8..start + 12].fill(0);
            head = Some(start);
        }
        let sum = checksum(&out[start..]);
        let row = 12 + i * 16;
        out[row..row + 4].copy_from_slice(&record.tag.to_bytes());
        out[row + 4..row + 8].copy_from_slice(&sum.to_be_bytes());
        out[row + 8..row + 12].copy_from_slice(&(start as u32).to_be_bytes());
        out[row + 12..row + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        out.resize(out.len().div_ceil(4) * 4, 0);
        if out.len() as u64 > LIMIT {
            return Err(invalid("单个字体不能超过 128 MB。"));
        }
    }
    if let Some(head) = head {
        let adjustment = 0xb1b0afbau32.wrapping_sub(checksum(&out));
        out[head + 8..head + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    Ok(out)
}
pub fn import(b: &Backend, request: ImportFontRequest) -> Result<Vec<FontEntry>> {
    let source = Path::new(&request.path);
    if !source.is_absolute()
        || !source.extension().is_some_and(|e| {
            ["ttf", "otf", "ttc"]
                .iter()
                .any(|ext| e.eq_ignore_ascii_case(ext))
        })
    {
        return Err(invalid("请选择 TTF、OTF 或 TTC 字体文件。"));
    }
    let file = fs::File::open(source).map_err(|_| invalid("字体文件无法读取。"))?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
    {
        return Err(invalid("请选择不超过 128 MB 的字体文件。"));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid("字体读取失败。"))?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid("单个字体不能超过 128 MB。"));
    }
    let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1);
    if count == 0 || count as usize > MAX_FONTS {
        return Err(invalid("字体集合中的字体数量超过支持范围。"));
    }
    let fallback = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("自定义字体");
    let mut imports = Vec::new();
    for index in 0..count {
        let face = ttf_parser::Face::parse(&bytes, index)
            .map_err(|_| invalid("字体文件损坏或格式不受支持。"))?;
        let data = if bytes.starts_with(b"ttcf") {
            standalone(&face)?
        } else {
            bytes.clone()
        };
        let ext = if data.starts_with(b"OTTO") {
            "otf"
        } else {
            "ttf"
        };
        let id = format!("{:x}", Sha256::digest(&data));
        let range = face
            .variation_axes()
            .into_iter()
            .find(|a| a.tag == ttf_parser::Tag::from_bytes(b"wght"))
            .map(|a| {
                [
                    a.min_value.clamp(100., 900.) as u16,
                    a.max_value.clamp(100., 900.) as u16,
                ]
            });
        imports.push((
            FontEntry {
                filename: format!("{id}.{ext}"),
                id,
                name: font_name(&face, &[4, 6, 1], fallback),
                family: font_name(&face, &[16, 1], fallback),
                format: ext.to_uppercase(),
                weight: face.weight().to_number().clamp(1, 1000),
                weight_range: range,
                size_bytes: data.len() as u64,
                imported_at: now(),
            },
            data,
        ));
    }
    let dir = directory(b)?;
    let mut library: Vec<FontEntry> = b.database()?.setting(KEY)?.unwrap_or_default();
    let new_count = imports
        .iter()
        .filter(|(font, _)| !library.iter().any(|f| f.id == font.id))
        .count();
    if library.len() + new_count > MAX_FONTS {
        return Err(invalid("最多保存 64 个字体，请先删除不再使用的字体。"));
    }
    let mut created = Vec::new();
    let result = (|| {
        for (font, data) in &imports {
            let registered = library.iter().any(|f| f.id == font.id);
            let dest = dir.join(&font.filename);
            if dest.exists() {
                if !dest
                    .canonicalize()
                    .is_ok_and(|path| path.parent() == Some(dir.as_path()))
                {
                    return Err(invalid("字体缓存位置无效。"));
                }
                let previous = fs::read(&dest).map_err(|_| invalid("字体缓存无法读取。"))?;
                if previous.as_slice() != data.as_slice() {
                    return Err(invalid("字体缓存损坏，请删除该字体后重新导入。"));
                }
            } else {
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&dest)
                    .map_err(|_| invalid("字体保存失败。"))?;
                created.push(dest);
                file.write_all(data)
                    .map_err(|_| invalid("字体保存失败。"))?;
                file.sync_all().map_err(|_| invalid("字体保存失败。"))?;
            }
            if !registered {
                library.push(font.clone());
            }
        }
        for (font, data) in &imports {
            super::asset_registry::record_verified(
                b,
                crate::database::assets::AssetEntity::Font,
                &font.id,
                &format!("fonts/{}", font.filename),
                &font.id,
                data.len() as u64,
            )?;
        }
        b.database()?.put_setting(KEY, &library)?;
        Ok(library)
    })();
    if result.is_err() {
        for path in created {
            let _ = fs::remove_file(path);
        }
    }
    result
}
pub fn delete(b: &Backend, request: DeleteFontRequest) -> Result<DeleteFontResult> {
    if !request.confirmed || !valid_id(&request.id) {
        return Err(invalid("请确认要删除的字体。"));
    }
    let dir = directory(b)?;
    let mut db = b.database()?;
    let mut fonts: Vec<FontEntry> = db.setting(KEY)?.unwrap_or_default();
    let font = fonts
        .iter()
        .find(|f| f.id == request.id)
        .cloned()
        .ok_or_else(|| invalid("字体已不存在。"))?;
    if !valid_filename(&font.filename) {
        return Err(invalid("字体记录无效。"));
    }
    fonts.retain(|f| f.id != request.id);
    let mut settings: app_settings::Settings = db.setting(app_settings::KEY)?.unwrap_or_default();
    for selected in [
        &mut settings.typography.body_font_id,
        &mut settings.typography.title_font_id,
    ] {
        if selected.as_ref() == Some(&request.id) {
            *selected = None;
        }
    }
    db.put_settings_atomic(&[
        (
            KEY,
            serde_json::to_value(&fonts).map_err(|_| invalid("字体记录无法保存。"))?,
        ),
        (
            app_settings::KEY,
            serde_json::to_value(&settings).map_err(|_| invalid("字体设置无法保存。"))?,
        ),
    ])?;
    // The registry is authoritative. A failed cache cleanup must never leave an
    // active preference pointing to a deleted face, nor touch the original file.
    let path = dir.join(font.filename);
    if path
        .canonicalize()
        .is_ok_and(|p| p.parent() == Some(dir.as_path()))
    {
        let _ = fs::remove_file(path);
    }
    Ok(DeleteFontResult {
        fonts,
        typography: settings.typography,
    })
}
pub fn read_cached(b: &Backend, filename: &str) -> Result<Vec<u8>> {
    if !valid_filename(filename) {
        return Err(invalid("字体文件名无效。"));
    }
    if !list(b)?.iter().any(|f| f.filename == filename) {
        return Err(invalid("字体未导入。"));
    }
    let dir = directory(b)?;
    let path = dir
        .join(filename)
        .canonicalize()
        .map_err(|_| invalid("字体缓存不存在。"))?;
    if path.parent() != Some(dir.as_path()) {
        return Err(invalid("字体缓存位置无效。"));
    }
    let file = fs::File::open(path).map_err(|_| invalid("字体缓存无法读取。"))?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid("字体缓存读取失败。"))?;
    if bytes.len() as u64 > LIMIT {
        return Err(ServiceError(ErrorCode::PathInvalid, "字体缓存过大。"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &[u8] = include_bytes!("fonts/tests/fixtures/demo.ttf");
    #[test]
    fn fonts_are_copied_deduplicated_and_delete_resets_only_selected_faces() {
        let root = std::env::temp_dir().join(super::super::id());
        let source = root.join("original.ttf");
        let b = Backend::open(root.join("data")).unwrap();
        fs::write(&source, FIXTURE).unwrap();
        let fonts = import(
            &b,
            ImportFontRequest {
                path: source.to_string_lossy().into_owned(),
            },
        )
        .unwrap();
        assert_eq!(fonts.len(), 1);
        let font = &fonts[0];
        assert_eq!(
            b.database()
                .unwrap()
                .get_asset(&font.id)
                .unwrap()
                .unwrap()
                .managed_relative_path,
            format!("fonts/{}", font.filename)
        );
        assert_eq!(
            import(
                &b,
                ImportFontRequest {
                    path: source.to_string_lossy().into_owned()
                }
            )
            .unwrap()
            .len(),
            1
        );
        let mut settings = app_settings::get(&b).unwrap();
        settings.theme = "dark".into();
        settings.typography = app_settings::Typography {
            body_font_id: Some(font.id.clone()),
            title_font_id: Some(font.id.clone()),
            text_scale: 130,
            body_weight: 600,
            title_weight: 700,
        };
        app_settings::save(&b, settings).unwrap();
        assert!(delete(
            &b,
            DeleteFontRequest {
                id: font.id.clone(),
                confirmed: false
            }
        )
        .is_err());
        assert!(source.exists());
        fs::remove_file(&source).unwrap();
        assert_eq!(read_cached(&b, &font.filename).unwrap(), FIXTURE);
        let filename = font.filename.clone();
        let id = font.id.clone();
        drop(b);
        let b = Backend::open(root.join("data")).unwrap();
        assert_eq!(list(&b).unwrap().len(), 1);
        assert_eq!(
            app_settings::get(&b)
                .unwrap()
                .typography
                .body_font_id
                .as_deref(),
            Some(id.as_str())
        );
        let response = crate::font_protocol::response(
            Some(&b),
            &format!("/{filename}"),
            "http://tauri.localhost",
        );
        assert_eq!(response.status(), tauri::http::StatusCode::OK);
        assert_eq!(response.body(), FIXTURE);
        let result = delete(
            &b,
            DeleteFontRequest {
                id: id.clone(),
                confirmed: true,
            },
        )
        .unwrap();
        assert!(result.fonts.is_empty());
        assert!(
            result.typography.body_font_id.is_none() && result.typography.title_font_id.is_none()
        );
        assert_eq!(result.typography.text_scale, 130);
        assert_eq!(app_settings::get(&b).unwrap().theme, "dark");
        assert!(!b.data_directory.join("fonts").join(&filename).exists());
        assert!(read_cached(&b, &filename).is_err());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_fonts_and_unregistered_paths_are_rejected_without_writes() {
        let root = std::env::temp_dir().join(super::super::id());
        let b = Backend::open(root.join("data")).unwrap();
        let source = root.join("bad.ttf");
        fs::write(&source, b"not a font").unwrap();
        assert!(import(
            &b,
            ImportFontRequest {
                path: source.to_string_lossy().into_owned()
            }
        )
        .is_err());
        assert!(list(&b).unwrap().is_empty());
        for path in [
            "/../galgame-manager.sqlite3",
            "/nested/file.ttf",
            "/%2e%2e/secret.ttf",
            "/C:/Windows/a.ttf",
        ] {
            assert_eq!(
                crate::font_protocol::response(Some(&b), path, "http://tauri.localhost").status(),
                tauri::http::StatusCode::BAD_REQUEST
            );
        }
        let filename = format!("{}.ttf", "a".repeat(64));
        assert!(read_cached(&b, &filename).is_err());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn collection_faces_are_extracted_with_valid_checksums_and_reimport_repairs_missing_cache() {
        let root = std::env::temp_dir().join(super::super::id());
        let b = Backend::open(root.join("data")).unwrap();
        let mut collection = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
        collection.extend_from_slice(&20u32.to_be_bytes());
        collection.extend_from_slice(&(20u32 + FIXTURE.len() as u32).to_be_bytes());
        for base in [20u32, 20u32 + FIXTURE.len() as u32] {
            let mut data = FIXTURE.to_vec();
            let count = u16::from_be_bytes(data[4..6].try_into().unwrap()) as usize;
            for i in 0..count {
                let at = 12 + i * 16 + 8;
                let offset = u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
                data[at..at + 4].copy_from_slice(&(base + offset).to_be_bytes());
            }
            collection.extend(data);
        }
        let source = root.join("collection.ttc");
        fs::write(&source, &collection).unwrap();
        let imported = import(
            &b,
            ImportFontRequest {
                path: source.to_string_lossy().into_owned(),
            },
        )
        .unwrap();
        assert_eq!(imported.len(), 1); // Identical faces share one cache entry.
        let font = &imported[0];
        let data = read_cached(&b, &font.filename).unwrap();
        assert!(ttf_parser::Face::parse(&data, 0).is_ok());
        assert_eq!(checksum(&data), 0xb1b0afba);
        fs::remove_file(b.data_directory.join("fonts").join(&font.filename)).unwrap();
        assert_eq!(
            import(
                &b,
                ImportFontRequest {
                    path: source.to_string_lossy().into_owned()
                }
            )
            .unwrap()
            .len(),
            1
        );
        assert_eq!(read_cached(&b, &font.filename).unwrap(), data);
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn linked_font_directory_cannot_escape_portable_data() {
        let root = std::env::temp_dir().join(super::super::id());
        let b = Backend::open(root.join("data")).unwrap();
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, b.data_directory.join("fonts")).unwrap();
        let source = root.join("original.ttf");
        fs::write(&source, FIXTURE).unwrap();
        assert!(import(
            &b,
            ImportFontRequest {
                path: source.to_string_lossy().into_owned()
            }
        )
        .is_err());
        assert!(list(&b).unwrap().is_empty());
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
}
