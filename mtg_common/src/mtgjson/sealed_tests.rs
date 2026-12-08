//! Tests for the sealed catalog and set-file parsing.

use super::*;
use crate::mtgjson::MtgjsonClient;
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[test]
fn set_codes_are_checked_not_cleaned() {
    for ok in ["TDM", "10E", "PLST", "2X2", "PMH3", "tdm", "PF25ABCD"] {
        assert!(is_safe_set_code(ok), "{ok}");
    }
    for bad in [
        "",
        "A",
        "PF25ABCDE",
        "../X",
        "T D",
        "TDM/",
        "TDM.json",
        "TDḾ",
        "T_D",
        "%2e%2e",
    ] {
        assert!(!is_safe_set_code(bad), "{bad}");
    }
}

#[test]
fn set_file_names_follow_mtgjson() {
    assert_eq!(set_file_name("tdm").as_deref(), Some("TDM"));
    // Conflux: MTGJSON publishes Windows-reserved names with a trailing `_`.
    assert_eq!(set_file_name("con").as_deref(), Some("CON_"));
    assert_eq!(set_file_name("LPT1").as_deref(), Some("LPT1_"));
    assert_eq!(set_file_name("../etc"), None);
    assert_eq!(
        set_url("https://mtgjson.com/api/v5/", "tdm").unwrap(),
        "https://mtgjson.com/api/v5/TDM.json"
    );
    assert!(set_url("https://mtgjson.com/api/v5", "a/b").is_err());
}

#[test]
fn kinds_by_category_and_subtype() {
    let kind = |c: &str, s: &str| SealedKind::of(Some(c), Some(s));
    assert_eq!(kind("booster_box", "play"), Some(SealedKind::BoosterBox));
    assert_eq!(
        kind("booster_pack", "collector"),
        Some(SealedKind::BoosterPack)
    );
    assert_eq!(kind("bundle", "gift_bundle"), Some(SealedKind::Bundle));
    assert_eq!(
        kind("limited_aid_tool", "prerelease_kit"),
        Some(SealedKind::PrereleaseKit)
    );
    assert_eq!(kind("limited_aid_tool", "draft_set"), None);
    assert_eq!(kind("booster_case", "play"), None);
    assert_eq!(kind("deck", "commander"), None);
    assert_eq!(kind("booster_box", "mtgo_redemption"), None);
    assert_eq!(SealedKind::of(None, Some("play")), None);
}

fn set_list() -> Value {
    json!({ "meta": { "version": "5.3.0+20261208" }, "data": [
        { "code": "TDM", "name": "Tarkir: Dragonstorm", "releaseDate": "2025-04-11",
          "sealedProduct": [
            { "uuid": "box", "name": "TDM Play Booster Box", "category": "booster_box",
              "subtype": "play", "identifiers": { "mcmId": "813081" },
              "contents": { "sealed": [{ "count": 30, "uuid": "pack", "set": "tdm" }] } },
            // Nested in the box; ranked itself too.
            { "uuid": "pack", "name": "TDM Play Booster Pack", "category": "booster_pack",
              "subtype": "play", "identifiers": { "mcmId": 813079 },
              "contents": { "pack": [{ "code": "play", "set": "tdm" },
                                     { "code": "play", "set": "../x" }] } },
            { "uuid": "bundle", "name": "TDM Bundle", "category": "bundle", "subtype": "default",
              "identifiers": { "mcmId": "813082" },
              "contents": {
                "card": [{ "uuid": "promo", "set": "tdm", "name": "Temur Battlecrier",
                           "number": "425", "foil": true }],
                "deck": [{ "name": "TDM Bundle Land Pack", "set": "tdm" }],
                "other": [{ "name": "Spindown" }],
                "sealed": [{ "count": 9, "uuid": "pack" }, { "count": 0, "uuid": "pack" }] } },
            { "uuid": "kit", "name": "TDM Prerelease Kit", "category": "limited_aid_tool",
              "subtype": "prerelease_kit", "identifiers": { "mcmId": "813083" },
              "contents": { "pack": [{ "code": "prerelease", "set": "tdm" }],
                            "sealed": [{ "count": 5, "uuid": "other-set-pack" }] } },
            { "uuid": "case", "name": "TDM Box Case", "category": "booster_case",
              "subtype": "play", "contents": { "sealed": [{ "count": 6, "uuid": "box" }] } },
            { "uuid": "sample", "name": "Sample deck", "category": "deck", "subtype": "theme",
              "identifiers": { "mcmId": "1" },
              "contents": { "variable": [{ "configs": [] }] } },
            { "uuid": "varied", "name": "Mystery Pack", "category": "booster_pack",
              "subtype": "default", "identifiers": { "mcmId": "2" },
              "contents": { "variable": [{ "configs": [] }] } },
            { "uuid": "no-id", "name": "Pack without Cardmarket id", "category": "booster_pack",
              "subtype": "play", "contents": { "pack": [{ "code": "play", "set": "tdm" }] } }
          ] },
        { "code": "XYZ", "name": "Other set", "releaseDate": "2025-01-01", "isOnlineOnly": false,
          "sealedProduct": [
            // Not ranked (no id), but nested in the kit: kept.
            { "uuid": "other-set-pack", "name": "Other pack", "category": "booster_pack",
              "subtype": "play", "contents": { "pack": [{ "code": "play", "set": "xyz" }] } }
          ] },
        { "code": "OLD", "name": "Unused set", "sealedProduct": [
            { "uuid": "d", "name": "A deck", "category": "deck", "identifiers": { "mcmId": "3" } }
          ] },
        { "code": "../", "name": "Broken", "sealedProduct": [] }
    ]})
}

#[test]
fn the_catalog_keeps_ranked_products_and_their_contents() {
    let bytes = serde_json::to_vec(&set_list()).unwrap();
    let catalog = parse_sealed_catalog(&bytes).unwrap();
    assert_eq!(catalog.mtgjson_version.as_deref(), Some("5.3.0+20261208"));
    let uuids: Vec<&str> = catalog.products.iter().map(|p| p.uuid.as_str()).collect();
    assert_eq!(
        uuids,
        ["box", "pack", "bundle", "kit", "varied", "other-set-pack"],
        "no Cardmarket id and nested nowhere: left out"
    );
    let codes: Vec<&str> = catalog.sets.iter().map(|s| s.code.as_str()).collect();
    assert_eq!(codes, ["TDM", "XYZ"]);

    let find = |uuid: &str| catalog.products.iter().find(|p| p.uuid == uuid).unwrap();
    let pack = find("pack");
    assert_eq!(pack.mcm_id, Some(813079), "numeric ids are read too");
    assert_eq!(
        pack.contents.packs,
        [PackRef {
            set_code: "TDM".into(),
            code: "play".into()
        }],
        "the unsafe set code is dropped"
    );
    let bundle = find("bundle");
    assert_eq!(bundle.kind(), Some(SealedKind::Bundle));
    assert_eq!(
        bundle.contents.sealed,
        [("pack".to_string(), 9)],
        "count 0 dropped"
    );
    assert_eq!(bundle.contents.cards.len(), 1);
    assert!(bundle.contents.cards[0].foil);
    assert_eq!(bundle.contents.cards[0].set_code, "TDM");
    assert_eq!(bundle.contents.decks[0].name, "TDM Bundle Land Pack");
    assert_eq!(bundle.contents.other, ["Spindown"]);
    assert!(find("varied").contents.variable);
    assert_eq!(find("kit").kind(), Some(SealedKind::PrereleaseKit));
    assert!(catalog.validate().is_ok());
}

#[test]
fn a_tampered_catalog_fails_validation() {
    let bytes = serde_json::to_vec(&set_list()).unwrap();
    let mut catalog = parse_sealed_catalog(&bytes).unwrap();
    catalog.products[1].contents.packs[0].set_code = "../../x".into();
    assert!(catalog.validate().is_err());
    let mut catalog = parse_sealed_catalog(&bytes).unwrap();
    catalog.products[0].contents.sealed[0].1 = 1_000_000;
    assert!(catalog.validate().is_err());
}

fn set_file() -> Value {
    json!({ "meta": { "version": "v" }, "data": {
        "code": "TDM", "name": "Tarkir: Dragonstorm", "releaseDate": "2025-04-11",
        "booster": {
            "play": {
                "name": "Tarkir: Dragonstorm Play Booster",
                "boosters": [
                    { "contents": { "common": 2, "rare": 1 }, "weight": 3 },
                    { "contents": { "common": 2, "foilRare": 1 }, "weight": 1 }
                ],
                "boostersTotalWeight": 4,
                "sheets": {
                    "common": { "cards": { "c2": 1, "c1": 1 }, "foil": false, "totalWeight": 2 },
                    "rare": { "cards": { "r1": 2, "m1": 1 }, "foil": false, "totalWeight": 3,
                              "balanceColors": true },
                    "foilRare": { "cards": { "r1": 1 }, "foil": true, "totalWeight": 1 }
                },
                "sourceSetCodes": ["tdm", "SPG", "TDM"]
            },
            // Names a sheet that does not exist: left out.
            "broken": {
                "boosters": [{ "contents": { "missing": 1 }, "weight": 1 }],
                "sheets": { "common": { "cards": { "c1": 1 }, "foil": false } },
                "sourceSetCodes": ["TDM"]
            },
            // An unsafe source set: left out, not cleaned up.
            "unsafe": {
                "boosters": [{ "contents": { "common": 1 }, "weight": 1 }],
                "sheets": { "common": { "cards": { "c1": 1 }, "foil": false } },
                "sourceSetCodes": ["../etc"]
            },
            "zero": {
                "boosters": [{ "contents": { "common": 1 }, "weight": 0 }],
                "sheets": { "common": { "cards": { "c1": 1 }, "foil": false } },
                "sourceSetCodes": ["TDM"]
            }
        },
        "cards": [
            { "uuid": "c1", "name": "Common One", "number": "1", "rarity": "common",
              "identifiers": { "mcmId": "101" } },
            { "uuid": "c2", "name": "Common Two", "number": "2", "rarity": "common",
              "identifiers": {} },
            { "uuid": "r1", "name": "Rare", "number": "3", "rarity": "rare",
              "identifiers": { "mcmId": "103" } },
            { "name": "No uuid" }
        ]
    }})
}

#[test]
fn set_files_keep_valid_booster_configurations() {
    let bytes = serde_json::to_vec(&set_file()).unwrap();
    let data = parse_set_file(&bytes).unwrap();
    assert_eq!(data.code, "TDM");
    assert_eq!(data.boosters.keys().collect::<Vec<_>>(), ["play"]);
    let play = &data.boosters["play"];
    assert_eq!(
        play.name.as_deref(),
        Some("Tarkir: Dragonstorm Play Booster")
    );
    assert_eq!(play.total_weight(), 4.0);
    assert_eq!(play.source_set_codes, ["SPG", "TDM"]);
    let common = &play.sheets["common"];
    assert_eq!(
        common.cards,
        [("c1".to_string(), 1.0), ("c2".to_string(), 1.0)],
        "sorted by uuid"
    );
    assert!(play.sheets["foilRare"].foil);
    assert_eq!(play.sheets["rare"].total_weight(), 3.0);
    assert_eq!(data.cards.len(), 3);
    assert_eq!(data.cards["c1"].mcm_id, Some(101));
    assert_eq!(data.cards["c2"].mcm_id, None);
    assert_eq!(data.cards["r1"].rarity.as_deref(), Some("rare"));
    assert!(data.validate().is_ok());
}

#[test]
fn tampered_set_data_fails_validation() {
    let bytes = serde_json::to_vec(&set_file()).unwrap();
    let data = parse_set_file(&bytes).unwrap();
    let broken = |change: fn(&mut SetData)| {
        let mut d = data.clone();
        change(&mut d);
        d.validate().is_err()
    };
    assert!(broken(|d| d.code = "../x".into()));
    assert!(broken(|d| d.boosters.get_mut("play").unwrap().variants
        [0]
    .weight = f64::NAN));
    assert!(broken(|d| d.boosters.get_mut("play").unwrap().variants
        [0]
    .weight = -1.0));
    assert!(broken(|d| {
        let play = d.boosters.get_mut("play").unwrap();
        play.variants[0].contents.insert("gone".into(), 1);
    }));
    assert!(broken(|d| {
        let play = d.boosters.get_mut("play").unwrap();
        play.variants[0].contents.insert("common".into(), 500);
    }));
    assert!(broken(|d| {
        let sheet = d.boosters.get_mut("play").unwrap().sheets.get_mut("common");
        sheet.unwrap().cards.clear();
    }));
    assert!(broken(|d| d
        .boosters
        .get_mut("play")
        .unwrap()
        .source_set_codes = vec!["a/b".into()]));
    assert!(broken(|d| d.cards.get_mut("c1").unwrap().mcm_id = Some(0)));
}

#[test]
fn a_set_file_without_code_is_refused() {
    let body = json!({ "data": { "name": "x", "cards": [] } });
    assert!(parse_set_file(&serde_json::to_vec(&body).unwrap()).is_err());
}

#[tokio::test]
async fn the_client_fetches_set_files_by_safe_codes_only() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/TDM.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(set_file()))
        .expect(1)
        .mount(&server)
        .await;
    let con = json!({ "data": { "code": "CON", "name": "Conflux", "cards": [] } });
    Mock::given(method("GET"))
        .and(path("/CON_.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(con))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/SetList.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(set_list()))
        .expect(1)
        .mount(&server)
        .await;
    let client = MtgjsonClient::new(&server.uri());
    let data = client.set_file("tdm").await.unwrap();
    assert_eq!(data.boosters.len(), 1);
    assert_eq!(client.set_file("CON").await.unwrap().code, "CON");
    assert!(client.set_file("../SetList").await.is_err());
    let catalog = client.sealed_catalog().await.unwrap();
    assert_eq!(catalog.products.len(), 6);
    // `expect(1)` on each mock: the unsafe code sent no request.
}

#[tokio::test]
async fn oversized_set_files_are_refused() {
    let server = MockServer::start().await;
    let big = vec![b' '; MAX_SET_FILE_BYTES + 1];
    Mock::given(method("GET"))
        .and(path("/BIG.json"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(big))
        .mount(&server)
        .await;
    let err = MtgjsonClient::new(&server.uri())
        .set_file("BIG")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("exceeds"), "{err}");
}
