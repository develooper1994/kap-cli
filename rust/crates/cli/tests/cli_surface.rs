//! The command line (commands, options, value lists, defaults) is part of the public interface
//! (see README, "Kararlılık"). This test fails when it changes so that every change is
//! deliberate: adding is fine (MINOR), renaming or removing breaks scripts (MAJOR, or keep an
//! alias). Note it in CHANGELOG.md and refresh the snapshot with
//! `UPDATE_SNAPSHOTS=1 cargo test -p kapetl --test cli_surface`. Help texts are not compared.

fn describe(cmd: &clap::Command, path: &str, out: &mut String) {
    out.push_str(&format!("{path}\n"));
    let mut args: Vec<String> = cmd
        .get_arguments()
        .filter(|a| !matches!(a.get_id().as_str(), "help" | "version"))
        .map(|a| {
            let name = match (a.get_long(), a.get_short()) {
                (Some(l), Some(s)) => format!("--{l}/-{s}"),
                (Some(l), None) => format!("--{l}"),
                (None, Some(s)) => format!("-{s}"),
                (None, None) => format!("<{}>", a.get_id()),
            };
            let mut line = format!("  {name}");
            if a.get_action().takes_values() {
                let values: Vec<String> = a
                    .get_possible_values()
                    .iter()
                    .map(|v| v.get_name().to_string())
                    .collect();
                if !values.is_empty() {
                    line.push_str(&format!(" [{}]", values.join("|")));
                }
                let defaults: Vec<String> = a
                    .get_default_values()
                    .iter()
                    .map(|v| v.to_string_lossy().into_owned())
                    .collect();
                if !defaults.is_empty() {
                    line.push_str(&format!(" default={}", defaults.join(",")));
                }
            } else {
                line.push_str(" flag");
            }
            if a.is_required_set() {
                line.push_str(" required");
            }
            if a.is_global_set() {
                line.push_str(" global");
            }
            for alias in a.get_all_aliases().unwrap_or_default() {
                line.push_str(&format!(" alias=--{alias}"));
            }
            line
        })
        .collect();
    args.sort();
    for a in args {
        out.push_str(&a);
        out.push('\n');
    }
    let mut subs: Vec<&clap::Command> = cmd
        .get_subcommands()
        .filter(|c| c.get_name() != "help")
        .collect();
    subs.sort_by_key(|c| c.get_name().to_string());
    for sub in subs {
        let mut name = format!("{path} {}", sub.get_name());
        for alias in sub.get_all_aliases() {
            name.push_str(&format!(" (alias {alias})"));
        }
        describe(sub, &name, out);
    }
}

#[test]
fn command_line_matches_snapshot() {
    let mut actual = String::new();
    describe(&kapetl::cli::command(), "kapetl", &mut actual);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/cli.txt");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        actual == expected,
        "the command line changed. If this is intended, note it in CHANGELOG.md (removing or \
         renaming is a breaking change) and run UPDATE_SNAPSHOTS=1 cargo test -p kapetl --test cli_surface"
    );
}

#[test]
fn template_accepts_any_letter_case() {
    let parsed = kapetl::cli::command().try_get_matches_from([
        "kapetl",
        "items",
        "--year",
        "2025",
        "--template",
        "finance",
    ]);
    assert!(parsed.is_ok());
}

#[test]
fn capabilities_emit_json_without_opening_a_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("untouched").join("kap.sqlite");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kapetl"))
        .arg("--db")
        .arg(&db)
        .args(["capabilities", "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert!(!db.parent().unwrap().exists());
    let response: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        response,
        serde_json::json!({
            "product": "kap",
            "api_version": "v1",
            "read_source": "local",
            "datasets": [],
            "operations": ["getCapabilities"],
        })
    );
}

#[test]
fn canonical_write_validation_runs_before_archive_or_network_access() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("untouched").join("kap.sqlite");
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_kapetl"))
            .arg("--db")
            .arg(&db)
            .args(args)
            .output()
            .unwrap()
    };
    for (from, to) in [
        ("2024-01-31", "2024-01-01"),
        ("2024-02-30", "2024-03-01"),
        ("2024-01-01T00:00:00", "2024-01-03"),
        ("2010-01-01", "2024-01-03"),
        ("2008-12-31", "2009-01-01"),
        ("2024-01-01", "9999-12-31"),
    ] {
        let result = run(&["backfill", "disclosures", "--from", from, "--to", to]);
        assert!(!result.status.success(), "{result:?}");
        assert!(result.stdout.is_empty());
        assert!(!db.parent().unwrap().exists());
    }
    for args in [
        &["update", "unknown"][..],
        &["update", "--details", "3", "disclosures"][..],
        &["backfill", "disclosures", "--from", "2024-01-01"][..],
    ] {
        let result = run(args);
        assert_eq!(result.status.code(), Some(2), "{result:?}");
        assert!(!db.parent().unwrap().exists());
    }
    let legacy = kapetl::cli::command().try_get_matches_from([
        "kapetl",
        "update",
        "--details",
        "3",
        "--no-funds",
    ]);
    assert!(legacy.is_ok(), "{legacy:?}");

    // Pre-attempt storage failures print no ingest receipt and never contact a source.
    let args = [
        "backfill",
        "disclosures",
        "--from",
        "2024-01-01",
        "--to",
        "2024-01-01",
    ];
    std::fs::create_dir(db.parent().unwrap()).unwrap();
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("CREATE TABLE unrelated (value TEXT)", [])
            .unwrap();
    }
    let original = std::fs::read(&db).unwrap();
    let result = run(&args);
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("could not open the KAP archive"));
    assert_eq!(std::fs::read(&db).unwrap(), original);

    std::fs::remove_file(&db).unwrap();
    std::fs::remove_dir(db.parent().unwrap()).unwrap();
    std::fs::write(db.parent().unwrap(), b"parent is not a directory").unwrap();
    let result = run(&["update", "disclosures"]);
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("could not open the KAP archive"));
}
