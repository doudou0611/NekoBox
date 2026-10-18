use super::*;

#[test]
fn identity_lookup_requires_exact_anchor_or_unique_exact_title() {
    let anchors = std::collections::BTreeMap::from([("vndb".into(), "v31813".into())]);
    let data = json!({"object":"list","items":[work()]});
    assert_eq!(
        identity_work(&data, &anchors, &[]).unwrap().unwrap()["id"],
        "517"
    );
    let wrong = std::collections::BTreeMap::from([("vndb".into(), "v1".into())]);
    assert!(identity_work(&data, &wrong, &["甜蜜女友2+".into()])
        .unwrap()
        .is_none());
    let empty = std::collections::BTreeMap::new();
    assert!(identity_work(&data, &empty, &["甜蜜女友2".into()])
        .unwrap()
        .is_none());
    let mut other = work();
    other["id"] = json!("518");
    let ambiguous = json!({"object":"list","items":[work(),other]});
    assert!(identity_work(&ambiguous, &empty, &["甜蜜女友2+".into()])
        .unwrap()
        .is_none());
}

fn work() -> Value {
    json!({
        "object":"work", "id":"517", "medium":"galgame", "display_name":"アマカノ２＋",
        "olang":"ja", "release_date":"2023-04-28",
        "localized": {"ja":{"value":"アマカノ２＋","is_machine":false},
            "zh-Hans":{"value":"甜蜜女友2+","is_machine":false}, "en":{"value":"Amakano 2+","is_machine":false}},
        "titles":[{"lang":"zh","title":"甜蜜女友２＋","is_machine":false}],
        "cover":{"url":"https://image.kungal.iloveren.link/small.webp","width":256,"height":180,"origin":"cover"},
        "covers":[
            {"url":"https://image.kungal.iloveren.link/back.webp","width":1800,"height":2200,"cover_kind":"pkgback"},
            {"url":"https://image.kungal.iloveren.link/front.webp","width":1538,"height":1080,"cover_kind":"pkgfront"}],
        "intros":[{"lang":"ja","value":"原文のあらすじ。","source":"vndb","is_machine":false},
            {"lang":"zh-Hans","value":"这是来源维护的中文简介。","source":"bangumi","is_machine":false}],
        "companies":[{"display_name":"开发商","attribution_role":"developer"},{"display_name":"发行商","attribution_role":"publisher"}],
        "ratings":[{"source":"vndb","score":8.6,"vote_count":400},{"source":"erogamescape","score":87,"vote_count":300}],
        "playtimes":[{"source":"vndb","minutes":1875,"vote_count":21}],
        "tags":[{"display_name":"恋爱"},{"display_name":"恋爱"},{"display_name":"校园"}],
        "credits":[{"role_key":"scenario","role_name":"剧本","credits":[{"id":"12","display_name":"作者"}]}],
        "refs":[{"source":"vndb","external_id":"v31813"},{"source":"vndb","external_id":"r101747"},{"source":"bangumi","external_id":"345691"}]
    })
}
#[test]
fn maps_all_core_fields_and_keeps_exact_identity_anchors() {
    let work = work();
    let fields = fields(&work)
        .unwrap()
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    for (key, value) in [
        ("title", "アマカノ２＋"),
        ("title_zh", "甜蜜女友2+"),
        ("title_en", "Amakano 2+"),
        ("developer", "开发商"),
        ("publisher", "发行商"),
        ("release_date", "2023-04-28"),
        ("source_rating", "8.60"),
        ("expected_play_time", "31 小时 15 分钟"),
        ("description_zh", "这是来源维护的中文简介。"),
    ] {
        assert_eq!(fields[key], value);
    }
    let refs: Value = serde_json::from_str(&fields["external_refs"]).unwrap();
    assert_eq!(refs[0]["external_id"], "v31813");
    assert_eq!(refs[1]["external_id"], "r101747");
    assert_eq!(refs[2]["external_id"], "345691");
    assert!(fields["staff"].contains("剧本"));
    assert_eq!(fields["source_tags"].lines().count(), 2);
    assert!(names(&work).contains(&("甜蜜女友２＋".into(), "zh".into())));
}
#[test]
fn cover_selection_prefers_usable_resolution_and_never_uses_blurred_or_back_images() {
    let mut work = work();
    assert_eq!(
        cover(&work).as_deref(),
        Some("https://image.kungal.iloveren.link/front.webp")
    );
    work["covers"].as_array_mut().unwrap().push(json!({"url":"https://image.kungal.iloveren.link/portrait.webp","width":800,"height":1100,"cover_kind":"main"}));
    assert_eq!(
        cover(&work).as_deref(),
        Some("https://image.kungal.iloveren.link/portrait.webp")
    );
    work["covers"] = json!([]);
    work["cover"]["origin"] = json!("censored");
    assert!(cover(&work).is_none());
}
#[test]
fn search_retains_provider_ids_and_matches_multilingual_names_without_guessing() {
    let data = json!({"object":"list","items":[work(),{"object":"work","medium":"novel","id":"23","display_name":"小说"}]});
    let found = candidates(&data, "甜蜜女友2+", false, "2026-10-17T00:00:00Z").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].provider, "kun");
    assert_eq!(found[0].remote_id, "517");
    assert_eq!(found[0].title_ja.as_deref(), Some("アマカノ２＋"));
    assert_eq!(found[0].title_zh.as_deref(), Some("甜蜜女友2+"));
    assert_eq!(found[0].title_en.as_deref(), Some("Amakano 2+"));
    assert_eq!(found[0].confidence, 1.0);
    assert_eq!(found[0].has_chinese_description, Some(true));
    assert_eq!(
        candidates(&data, "アマカノ2+", false, "now").unwrap()[0].confidence,
        1.0
    );
    assert_ne!(normalized("アマカノ2"), normalized("アマカノ２＋"));
    assert_eq!(
        candidates(&data, "其他游戏", false, "now").unwrap()[0].confidence,
        0.55
    );
    assert!(candidates(&json!({"items":[]}), "x", false, "now").is_err());
}
#[test]
fn rating_scales_are_normalized_once_and_raw_scores_remain_available() {
    for (source, score, expected) in [
        ("nextmoe", 8.1, "8.10"),
        ("erogamescape", 87.0, "8.70"),
        ("dlsite", 4.3, "8.60"),
    ] {
        let mut w = work();
        w["ratings"] = json!([{"source":source,"score":score}]);
        let fields = fields(&w)
            .unwrap()
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(fields["source_rating"], expected);
        let original: Value = serde_json::from_str(&fields["source_ratings"]).unwrap();
        assert_eq!(original[0]["score"], score);
    }
    let mut w = work();
    w["ratings"] = json!([{"source":"new_unknown_scale","score":90}]);
    assert!(!fields(&w)
        .unwrap()
        .iter()
        .any(|(f, _)| f == "source_rating"));
}
#[test]
fn trusts_only_the_official_image_host_and_rejects_non_game_or_invalid_identity() {
    assert!(trusted_image(
        "https://image.kungal.iloveren.link/aa/image.webp"
    ));
    for url in [
        "http://image.kungal.iloveren.link/a",
        "https://image.kungal.iloveren.link.evil/a",
        "https://user@image.kungal.iloveren.link/a",
        "https://image.kungal.iloveren.link:8443/a",
        "https://127.0.0.1/a",
    ] {
        assert!(!trusted_image(url));
    }
    for id in ["0", "../517", "-1", "", "517?nsfw=false"] {
        assert!(!valid_id(id));
    }
    let mut w = work();
    w["medium"] = json!("novel");
    assert!(fields(&w).is_err());
}
#[test]
fn mixed_field_retention_preserves_refs_without_creating_fake_source_bindings() {
    let mut db = Database::in_memory().unwrap();
    let game = db
        .import_installation(
            "/kun-fixture",
            "Fixture",
            None,
            crate::domain::protocol::InstallSource::Manual,
            &[],
            "fixture",
        )
        .unwrap();
    let mut original = Database::in_memory().unwrap();
    original.restore_verified_snapshot(&db).unwrap();
    db.apply_remote_fields(
        &game,
        "kun",
        "517",
        &fields(&work()).unwrap(),
        &[],
        &now(),
        true,
    )
    .unwrap();
    db.retain_metadata_groups(&game, &original, &["title".into()])
        .unwrap();
    let detail = db.get_game(&game).unwrap();
    assert!(detail
        .metadata
        .iter()
        .any(|f| f.provider == "kun" && f.field == "external_refs"));
    assert!(!detail.metadata.iter().any(|f| f.provider == "vndb"));
    let links = db.list_external_sources(&game).unwrap();
    assert!(links
        .iter()
        .any(|l| l.provider == "kun" && l.url == "https://www.kungal.com/galgame/517"));
    assert!(!links.iter().any(|l| l.provider == "vndb"));
}
