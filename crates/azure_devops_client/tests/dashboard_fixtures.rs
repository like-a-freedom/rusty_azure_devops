//! Pins dashboard API-profile and response conventions recorded in the
//! sanitized fixture manifests.
//!
//! The fixture README documents each source. These assertions keep profile
//! version suffixes and response conventions executable; wire tests do not
//! claim live compatibility for every server release.

use std::fs;
use std::path::PathBuf;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dashboard")
}

fn load_json(rel: &str) -> serde_json::Value {
    let path = fixtures_dir().join(rel);
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read fixture {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse fixture {}: {e}", path.display()))
}

/// Every API profile the client must speak, keyed by the manifest file name.
const PROFILES: &[&str] = &["6.0", "7.0", "7.1"];

/// The endpoint-family to API-version suffix mapping.
/// The suffix is identical for 6.0, 7.0 and 7.1; only the major.minor differs.
const DASHBOARD_SUFFIX: &str = "-preview.3";
const WIDGET_SUFFIX: &str = "-preview.2";
const WIDGETTYPE_SUFFIX: &str = "-preview.1";

#[test]
fn every_profile_declares_the_documented_api_versions() {
    for profile in PROFILES {
        let manifest = load_json(&format!("profiles/{profile}.json"));

        // Every profile manifest must retain its authoritative source link.
        let source = manifest
            .get("source")
            .and_then(|s| s.as_str())
            .unwrap_or_else(|| panic!("{profile}: fixture origin (source) missing"));
        assert!(
            source.starts_with("https://"),
            "{profile}: fixture origin must be a citable URL, got {source:?}"
        );

        let versions = manifest
            .get("api_versions")
            .unwrap_or_else(|| panic!("{profile}: api_versions missing"));

        // Core / WIT families use the plain major.minor documented for the
        // server release — no preview suffix.
        for family in ["projects", "teams", "queries"] {
            let got = versions[family].as_str().unwrap();
            assert_eq!(
                got, *profile,
                "{profile}: {family} must use the plain server version"
            );
        }

        // Dashboard-service families always carry a preview suffix, and the
        // suffix differs per resource but not per profile.
        let dashboards = versions["dashboards"].as_str().unwrap();
        let widgets = versions["widgets"].as_str().unwrap();
        let widgettypes = versions["widgettypes"].as_str().unwrap();
        assert_eq!(
            dashboards,
            format!("{profile}{DASHBOARD_SUFFIX}"),
            "{profile}: dashboards api-version"
        );
        assert_eq!(
            widgets,
            format!("{profile}{WIDGET_SUFFIX}"),
            "{profile}: widgets api-version"
        );
        assert_eq!(
            widgettypes,
            format!("{profile}{WIDGETTYPE_SUFFIX}"),
            "{profile}: widgettypes api-version"
        );
    }
}

#[test]
fn every_profile_uses_the_same_wire_conventions() {
    for profile in PROFILES {
        let manifest = load_json(&format!("profiles/{profile}.json"));

        // List operations are enveloped, single objects are bare.
        assert_eq!(
            manifest["list_envelope"], "count_value",
            "{profile}: list envelope"
        );
        assert_eq!(
            manifest["single_object_envelope"], "bare",
            "{profile}: single-object envelope"
        );

        // No `If-Match` header is used; the revision travels in the body.
        assert_eq!(
            manifest["conditional_request_header"],
            serde_json::Value::Null,
            "{profile}: dashboard writes must not use a conditional header"
        );
        assert_eq!(
            manifest["etag"]["body_field"], "eTag",
            "{profile}: body field spelling"
        );
        assert_eq!(
            manifest["etag"]["response_header"], "ETag",
            "{profile}: response header spelling"
        );

        // Microsoft documents both 200 and 204 for deletes; the client accepts
        // either success response.
        let codes = manifest["delete_status_codes"]
            .as_array()
            .unwrap_or_else(|| panic!("{profile}: delete_status_codes missing"));
        let mut got: Vec<i64> = codes.iter().map(|c| c.as_i64().unwrap()).collect();
        got.sort_unstable();
        assert_eq!(got, vec![200, 204], "{profile}: DELETE status codes");
    }
}

#[test]
fn every_profile_agrees_on_scope_enums() {
    // `WidgetScope` has no `project` value — that value exists only
    // on `DashboardScope`. Publishing `project` as a widget scope would be a
    // contract the server never honours.
    for profile in PROFILES {
        let manifest = load_json(&format!("profiles/{profile}.json"));
        let widget_scopes = manifest["widget_scope_values"].as_array().expect("scopes");
        let mut got: Vec<&str> = widget_scopes.iter().map(|s| s.as_str().unwrap()).collect();
        got.sort_unstable();
        assert_eq!(got, vec!["collection_User", "project_Team"], "{profile}");

        let dash_scopes = manifest["dashboard_scope_values"]
            .as_array()
            .expect("scopes");
        let mut got: Vec<&str> = dash_scopes.iter().map(|s| s.as_str().unwrap()).collect();
        got.sort_unstable();
        assert_eq!(
            got,
            vec!["collection_User", "project", "project_Team"],
            "{profile}"
        );
    }
}

#[test]
fn list_envelope_fixture_matches_the_declared_shape() {
    // The `{count, value}` envelope must actually be present in the response
    // fixtures the integration tests replay, otherwise a test could pass while
    // asserting against a shape no server sends.
    let list = load_json("responses/list_dashboards.json");
    assert!(list.get("count").and_then(|c| c.as_i64()).is_some());
    assert!(list.get("value").and_then(|v| v.as_array()).is_some());

    let widgets = load_json("responses/get_widgets.json");
    assert!(widgets.get("count").and_then(|c| c.as_i64()).is_some());
    assert!(widgets.get("value").and_then(|v| v.as_array()).is_some());

    let teams = load_json("responses/teams.json");
    assert!(teams.get("count").and_then(|c| c.as_i64()).is_some());

    // ...while single-object responses are bare, with no envelope wrapper.
    let dashboard = load_json("responses/get_dashboard_with_widgets.json");
    assert!(
        dashboard.get("count").is_none(),
        "a single dashboard must not be wrapped in a list envelope"
    );
    assert!(dashboard.get("id").is_some());
}

#[test]
fn fixture_ids_are_from_the_synthetic_block() {
    // README rule 1: every GUID lives in the reserved fixture block so no real
    // project, team, dashboard, widget or query can be addressed by one.
    let responses_dir = fixtures_dir().join("responses");
    let entries = fs::read_dir(&responses_dir).expect("read responses dir");
    let mut checked = 0;
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let raw = fs::read_to_string(&path).expect("read");
        let mut ids: Vec<String> = Vec::new();
        collect_guids(&raw, &mut ids);
        for id in ids {
            assert!(
                id.starts_with("10000000-0000-4000-8000-0000000000")
                    || id == "00000000-0000-0000-0000-000000000000",
                "{}: id {id} is outside the synthetic fixture block",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(
        checked > 0,
        "expected to find GUIDs in the response fixtures"
    );
}

/// Collects every RFC-4122-looking token in a JSON document, so the synthetic
/// block check covers nested objects (`dashboard.id`, `queryId`, …) without
/// modelling the whole fixture schema here.
fn collect_guids(raw: &str, out: &mut Vec<String>) {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i + 36 <= bytes.len() {
        let window = &raw[i..i + 36];
        let b = window.as_bytes();
        let is_guid_shape = b[8] == b'-'
            && b[13] == b'-'
            && b[18] == b'-'
            && b[23] == b'-'
            && window.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        if is_guid_shape {
            out.push(window.to_string());
            i += 36;
        } else {
            i += 1;
        }
    }
}
