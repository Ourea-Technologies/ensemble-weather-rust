//! Runs every program in `examples/` against the local stub API (with
//! `OUREA_BASE_URL` pointing at it), checks its output, and drives the
//! blocking client through the same stub. Nothing here touches the network.
//!
//! `cargo test` builds the examples before this test runs; a missing example
//! binary is a failure, not a skip.

mod support;

use std::path::PathBuf;
use std::process::Command;

fn example_binary(name: &str) -> PathBuf {
    // The examples are in target/<profile>/examples. The test binary is in
    // target/<profile>/deps, or, with cargo's separate build directory (the
    // default since Rust 1.100), deeper under target/<profile>/build; so look
    // in every ancestor of the test binary.
    let exe = std::env::current_exe().unwrap();
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let found = exe
        .ancestors()
        .map(|dir| dir.join("examples").join(&file))
        .find(|path| path.is_file());
    found.unwrap_or_else(|| {
        panic!(
            "example binary {file} is missing above {}; run `cargo test` (which builds examples)",
            exe.display()
        )
    })
}

fn run(name: &str, base_url: &str, api_key: Option<&str>) -> String {
    let mut cmd = Command::new(example_binary(name));
    cmd.env("OUREA_BASE_URL", base_url)
        .env_remove("OUREA_API_KEY");
    if let Some(key) = api_key {
        cmd.env("OUREA_API_KEY", key);
    }
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "{name} failed ({}):\n{stdout}\n{stderr}",
        out.status
    );
    println!("--- {name}\n{stdout}");
    stdout
}

/// Each example, the key it runs with, and lines its output must contain.
const CASES: &[(&str, Option<&str>, &[&str])] = &[
    (
        "quickstart",
        None,
        &[
            "2026-11-15T00:00:00Z  -4.0–0.0 °C",
            "Chance of >= 152.4 mm of snow in 0-24 h: 42% (131 members)",
        ],
    ),
    (
        "point_forecast",
        None,
        &["set OUREA_API_KEY to your free API key"],
    ),
    (
        "point_forecast",
        Some("ow_stub_pro"),
        &[
            "Served from 45.340, -121.710 at 2600 (request)",
            "median temperature",
        ],
    ),
    (
        "chance_of_snow",
        None,
        &[
            "snowfall ge 152.4 mm (total) over 0-24 h:",
            "temperature le 0 °C (all) over 6-18 h",
        ],
    ),
    (
        "storm_total",
        None,
        &["precipitation 0-72 h: median 29.0 mm, 80% range 12.0–52.0 mm (131 members)"],
    ),
    (
        "search_and_catalog",
        None,
        &[
            "or/mt-hood-meadows  Mt. Hood Meadows (Hood River County)",
            "  2. Timberline",
        ],
    ),
    (
        "current_and_alerts",
        None,
        &["Snow", "1 alert(s)", "Winter Storm Warning [severe]"],
    ),
    (
        "error_handling",
        None,
        &[
            "models need Pro: `models` requires a Pro subscription.",
            "coordinate forecasts need a key:",
            "no rate-limit headers",
        ],
    ),
    (
        "error_handling",
        Some("ow_stub_pro"),
        &[
            "models: served",
            "coordinates: served",
            "outside coverage:",
            "status 404, request stub-request; see https://docs.oureawx.com/features/errors/#outside_coverage",
            "rate limit: 599 of 600 left, resets in 60 s (policy 600;w=60)",
        ],
    ),
    ("units", None, &["metric:", "°C", "imperial:", "°F"]),
    (
        "snow_report",
        None,
        &[
            " 1. Brundage Mountain",
            "11.431 in",
            "210.69 mm since 2026-10-01, 41% of normal",
            "alert: Winter Storm Warning (winter)",
            "avalanche zone Mt Hood: Considerable",
            "164 members from 5 models",
        ],
    ),
];

#[tokio::test(flavor = "multi_thread")]
async fn every_example_runs_against_the_stub() {
    let base = support::start().await;
    let cases = CASES;
    let mut handles = Vec::new();
    for &(name, key, wants) in cases {
        let base = base.clone();
        handles.push(tokio::task::spawn_blocking(move || {
            let out = run(name, &base, key);
            for want in wants {
                assert!(out.contains(want), "{name} output lacks {want:?}:\n{out}");
            }
        }));
    }
    let mut failures = Vec::new();
    for h in handles {
        if let Err(e) = h.await {
            failures.push(e.to_string());
        }
    }
    assert!(
        failures.is_empty(),
        "{} example runs failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[cfg(feature = "blocking")]
#[test]
fn the_blocking_client_works_end_to_end() {
    use ensemble_weather::{Chance, Threshold, Variable, blocking};

    let base = support::start_in_background();
    let client = blocking::Client::builder()
        .base_url(&base)
        .anonymous()
        .build()
        .unwrap();
    let f = client
        .forecast("or/mt-hood-meadows")
        .chance(Chance::at_least(Variable::Snowfall, Threshold::inches(6.0)))
        .send()
        .unwrap();
    assert_eq!(f.probabilities[0].value, Some(0.42));
    let again = client.forecast("or/mt-hood-meadows").send().unwrap();
    assert!(!again.meta.revalidated); // a different URL: no prob=
    let again = client.forecast("or/mt-hood-meadows").send().unwrap();
    assert!(
        again.meta.revalidated,
        "the second identical call revalidates with a 304"
    );
    let slugs: Vec<String> = client
        .catalog_locations()
        .items()
        .map(|r| r.map(|l| l.location.slug.unwrap_or_default()))
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(slugs, ["mt-hood-meadows", "timberline-lodge"]);
    let err = client
        .get_point_forecast(ensemble_weather::Point::new(45.0, -121.0))
        .send()
        .unwrap_err();
    assert_eq!(err.category(), ensemble_weather::Category::Permission);
}

/// For trying examples by hand: `cargo test --test examples -- --ignored
/// --nocapture serve_stub`, then `OUREA_BASE_URL=<printed URL> cargo run
/// --example quickstart` in another terminal. Serves for ten minutes.
#[tokio::test]
#[ignore = "a manual helper, not a test"]
async fn serve_stub() {
    let base = support::start().await;
    println!("stub API listening at {base}");
    tokio::time::sleep(std::time::Duration::from_secs(600)).await;
}

/// The first rust block in a README section, as a string.
fn readme_block(readme: &str, after: &str) -> String {
    let section = readme.split(after).nth(1).expect("the README section");
    section
        .split("```rust\n")
        .nth(1)
        .and_then(|s| s.split("```").next())
        .expect("a rust block")
        .to_owned()
}

/// An example's source without its `//!` header comment.
fn example_body(name: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let example = std::fs::read_to_string(root.join("examples").join(name)).unwrap();
    example
        .lines()
        .skip_while(|l| l.starts_with("//!"))
        .skip_while(|l| l.is_empty())
        .fold(String::new(), |mut out, l| {
            out.push_str(l);
            out.push('\n');
            out
        })
}

/// The README's quickstart leads with `examples/point_forecast.rs` and its
/// no-key snippet is `examples/quickstart.rs`, each without its header
/// comment, so the README can never rot.
#[test]
fn the_readme_quickstart_is_the_example() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    // A Windows checkout may have CRLF line endings.
    let readme = std::fs::read_to_string(root.join("README.md"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(
        readme_block(&readme, "## Quickstart"),
        example_body("point_forecast.rs"),
        "README quickstart and examples/point_forecast.rs differ"
    );
    assert_eq!(
        readme_block(&readme, "### No key: named locations"),
        example_body("quickstart.rs"),
        "README no-key snippet and examples/quickstart.rs differ"
    );
}
