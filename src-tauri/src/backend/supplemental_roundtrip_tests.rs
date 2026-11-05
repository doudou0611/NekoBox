//! Exercise the boundary between supplemental storage, backup and the media protocol.
use super::*;
use crate::database::supplemental::{
    content_sha256, SupplementalKind, SupplementalMedia, SupplementalSnapshot,
};
use serde_json::json;

#[test]
fn restored_supplemental_picture_is_served_without_the_original_file() {
    let root = std::env::temp_dir().join(format!("neko-supplemental-roundtrip-{}", id()));
    let source = Backend::open(root.join("source")).unwrap();
    let target = Backend::open(root.join("target")).unwrap();
    let game = source
        .database()
        .unwrap()
        .import_installation(
            "/fixture/supplemental-roundtrip",
            "fixture",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let snapshot = SupplementalSnapshot {
        provider: "kun".into(),
        subject_type: "work".into(),
        subject_id: "517".into(),
        kind: SupplementalKind::Story,
        variant: String::new(),
        payload: json!({"characters":[{"id":"12","image":{"url":"https://image.kungal.iloveren.link/portrait.png"}}]}),
        result_state: "found".into(),
        fetched_at: "2026-11-04T00:00:00Z".into(),
        next_cursor: None,
    };
    let revision = content_sha256(&snapshot.payload).unwrap();
    let snapshot_id = source
        .database()
        .unwrap()
        .save_supplemental_snapshot(
            &snapshot,
            Some(&game),
            Some("story"),
            Some("fixture-binding"),
        )
        .unwrap();
    let mut image = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(3, 4)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    let bytes = image.into_inner();
    let original = root.join("original.png");
    std::fs::write(&original, &bytes).unwrap();
    let asset = source.assets.import_file(&original).unwrap();
    asset_registry::record_verified_asset(
        &source,
        &asset.relative_path,
        &asset.sha256,
        asset.size_bytes,
    )
    .unwrap();
    source
        .database()
        .unwrap()
        .save_supplemental_media(&[SupplementalMedia {
            snapshot_id,
            content_revision: revision,
            slot_key: "character:12:portrait".into(),
            semantic_role: "portrait".into(),
            source_url: "https://image.kungal.iloveren.link/portrait.png".into(),
            asset_sha256: Some(asset.sha256.clone()),
            fetched_at: Some(snapshot.fetched_at.clone()),
        }])
        .unwrap();
    let categories = vec!["supplemental_data".into()];
    let data = source
        .database()
        .unwrap()
        .export_application_data(&categories)
        .unwrap();
    target
        .database()
        .unwrap()
        .restore_application_data(&data, &categories)
        .unwrap();
    std::fs::create_dir_all(target.data_directory.join("assets")).unwrap();
    std::fs::copy(
        source.data_directory.join(&asset.relative_path),
        target.data_directory.join(&asset.relative_path),
    )
    .unwrap();
    std::fs::remove_file(original).unwrap();
    drop(source);
    std::fs::remove_dir_all(root.join("source")).unwrap();
    let restored = target
        .database()
        .unwrap()
        .supplemental_snapshot("kun", "work", "517", SupplementalKind::Story, "")
        .unwrap()
        .unwrap();
    assert_eq!(restored.payload, snapshot.payload);
    let state = BackendState(Ok(target));
    let response = crate::libraryasset_protocol::serve(
        Some(&state),
        &format!("/{}", asset.sha256),
        "tauri://localhost",
    );
    assert_eq!(response.status(), tauri::http::StatusCode::OK);
    assert_eq!(response.body(), &bytes);
    let unknown = crate::libraryasset_protocol::serve(
        Some(&state),
        &format!("/{}", "0".repeat(64)),
        "tauri://localhost",
    );
    assert_eq!(unknown.status(), tauri::http::StatusCode::NOT_FOUND);
    drop(state);
    std::fs::remove_dir_all(root).unwrap();
}
