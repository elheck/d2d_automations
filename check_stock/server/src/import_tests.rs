use super::*;
use check_stock_core::models::Card;

/// A desktop-style database with `n` in-stock cards.
fn desktop_db(dir: &Path, n: usize) -> PathBuf {
    let db = InventoryDb::in_dir(dir);
    let cards: Vec<Card> = (0..n)
        .map(|i| {
            let mut card = Card::test_default();
            card.cardmarket_id = (1000 + i).to_string();
            card.name = format!("Card {i}");
            card
        })
        .collect();
    db.sync_inventory(&cards, "Magic").unwrap();
    db.path().to_path_buf()
}

fn rows(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM inventory_cards", [], |r| r.get(0))
        .unwrap()
}

fn leftovers(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.contains(".importing") || n.ends_with("-wal") || n.ends_with("-shm"))
        .collect()
}

#[test]
fn copies_the_desktop_database() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = desktop_db(desktop.path(), 3);

    let report = import_desktop(&source, data.path(), false).unwrap();
    assert_eq!(report.target, data.path().join("inventory.db"));
    assert_eq!(report.inventory_rows, 3);
    assert!(report.previous_kept_as.is_none());
    assert_eq!(rows(&report.target), 3);

    let conn = Connection::open(&report.target).unwrap();
    assert_eq!(
        migrations::current_version(&conn).unwrap(),
        migrations::LATEST
    );
    assert_eq!(
        migrations::get_meta(&conn, META_COPY_SOURCE).unwrap(),
        Some(source.canonicalize().unwrap().display().to_string())
    );
    assert_eq!(
        migrations::get_meta(&conn, META_COPY_TAKEN_AT).unwrap(),
        Some(report.taken_at.clone())
    );
    assert!(
        leftovers(data.path()).is_empty(),
        "{:?}",
        leftovers(data.path())
    );
}

#[test]
fn the_source_is_never_changed() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = desktop_db(desktop.path(), 5);
    let before = std::fs::read(&source).unwrap();
    let files_before = std::fs::read_dir(desktop.path()).unwrap().count();

    import_desktop(&source, data.path(), false).unwrap();

    assert_eq!(std::fs::read(&source).unwrap(), before, "byte for byte");
    assert_eq!(
        std::fs::read_dir(desktop.path()).unwrap().count(),
        files_before
    );
}

#[test]
fn an_existing_database_needs_replace() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = desktop_db(desktop.path(), 2);
    import_desktop(&source, data.path(), false).unwrap();

    match import_desktop(&source, data.path(), false) {
        Err(ImportError::TargetExists(path)) => assert_eq!(path, data.path().join("inventory.db")),
        other => panic!("expected TargetExists, got {other:?}"),
    }
}

#[test]
fn replace_keeps_the_previous_database() {
    let old_desktop = tempfile::tempdir().unwrap();
    let new_desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    import_desktop(&desktop_db(old_desktop.path(), 2), data.path(), false).unwrap();

    let report = import_desktop(&desktop_db(new_desktop.path(), 7), data.path(), true).unwrap();
    assert_eq!(rows(&report.target), 7);
    let kept = report.previous_kept_as.expect("previous database kept");
    assert!(kept
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("inventory.db.replaced-"));
    assert_eq!(rows(&kept), 2, "the backup holds the old data");
    assert!(
        leftovers(data.path()).is_empty(),
        "{:?}",
        leftovers(data.path())
    );
}

#[test]
fn replace_keeps_data_that_was_still_in_the_wal() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = desktop_db(desktop.path(), 1);
    import_desktop(&source, data.path(), false).unwrap();

    // A server wrote in WAL mode and crashed before a checkpoint. The files
    // as a crash leaves them are copied while the connection is still open
    // (a leaked open handle would block deleting the file on Windows).
    let target = data.path().join("inventory.db");
    let crashed = tempfile::tempdir().unwrap();
    {
        let conn = Connection::open(&target).unwrap();
        let _: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .unwrap();
        conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        migrations::set_meta(&conn, "only_in_wal", "yes").unwrap();
        for name in ["inventory.db", "inventory.db-wal"] {
            std::fs::copy(data.path().join(name), crashed.path().join(name)).unwrap();
        }
    }
    // Premise: the change is only in the WAL. The database file alone
    // (copied without its WAL) does not have it yet.
    assert!(crashed.path().join("inventory.db-wal").exists());
    let main_only = tempfile::tempdir().unwrap();
    std::fs::copy(
        crashed.path().join("inventory.db"),
        main_only.path().join("inventory.db"),
    )
    .unwrap();
    let main_conn = Connection::open(main_only.path().join("inventory.db")).unwrap();
    assert_eq!(
        migrations::get_meta(&main_conn, "only_in_wal").unwrap(),
        None
    );
    drop(main_conn);

    let report = import_desktop(&source, crashed.path(), true).unwrap();
    let kept = Connection::open(report.previous_kept_as.unwrap()).unwrap();
    assert_eq!(
        migrations::get_meta(&kept, "only_in_wal")
            .unwrap()
            .as_deref(),
        Some("yes")
    );
}

#[test]
fn the_server_database_cannot_import_itself() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    import_desktop(&desktop_db(desktop.path(), 1), data.path(), false).unwrap();
    let target = data.path().join("inventory.db");
    assert!(matches!(
        import_desktop(&target, data.path(), true),
        Err(ImportError::SameFile(_))
    ));
    assert_eq!(rows(&target), 1);
}

#[test]
fn a_missing_source_is_reported() {
    let data = tempfile::tempdir().unwrap();
    let missing = data.path().join("nope.db");
    assert!(matches!(
        import_desktop(&missing, data.path(), false),
        Err(ImportError::SourceMissing(_))
    ));
}

#[test]
fn files_that_are_not_inventory_databases_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();

    let text = dir.path().join("notes.db");
    std::fs::write(
        &text,
        "this is not a database, just some text that is long enough",
    )
    .unwrap();
    let other = dir.path().join("other.db");
    Connection::open(&other)
        .unwrap()
        .execute_batch("CREATE TABLE something (x INTEGER);")
        .unwrap();

    for source in [text, other] {
        match import_desktop(&source, data.path(), false) {
            // The import reports the canonical path (macOS: /var is
            // /private/var; Windows: \\?\ prefix and long folder names).
            Err(ImportError::NotAnInventoryDb(path, _)) => {
                assert_eq!(path, source.canonicalize().unwrap())
            }
            other => panic!(
                "expected NotAnInventoryDb for {}, got {other:?}",
                source.display()
            ),
        }
    }
    assert!(!data.path().join("inventory.db").exists());
    assert!(
        leftovers(data.path()).is_empty(),
        "{:?}",
        leftovers(data.path())
    );
}

#[test]
fn a_damaged_database_never_becomes_the_server_database() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = desktop_db(desktop.path(), 400);
    // Overwrite a page in the middle of the file (not the header page).
    let mut bytes = std::fs::read(&source).unwrap();
    let page = 4096;
    assert!(bytes.len() > 4 * page, "test database needs several pages");
    let start = bytes.len() / page / 2 * page;
    bytes[start..start + page].fill(0xA5);
    std::fs::write(&source, bytes).unwrap();

    let result = import_desktop(&source, data.path(), false);
    assert!(
        matches!(
            result,
            Err(ImportError::Corrupt(_) | ImportError::Sqlite(_))
        ),
        "{result:?}"
    );
    assert!(!data.path().join("inventory.db").exists());
    assert!(
        leftovers(data.path()).is_empty(),
        "{:?}",
        leftovers(data.path())
    );
}

#[test]
fn no_import_while_the_folder_is_in_use() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = desktop_db(desktop.path(), 1);
    let _server = DataDirLock::acquire(data.path()).unwrap();
    assert!(matches!(
        import_desktop(&source, data.path(), false),
        Err(ImportError::Lock(LockError::InUse(_)))
    ));
    assert!(!data.path().join("inventory.db").exists());
}

#[test]
fn a_stale_temp_file_from_an_interrupted_import_is_replaced() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    std::fs::write(data.path().join("inventory.db.importing"), "half a copy").unwrap();
    let report = import_desktop(&desktop_db(desktop.path(), 2), data.path(), false).unwrap();
    assert_eq!(rows(&report.target), 2);
    assert!(
        leftovers(data.path()).is_empty(),
        "{:?}",
        leftovers(data.path())
    );
}

#[test]
fn messages_explain_what_to_do() {
    let exists = ImportError::TargetExists("/srv/inventory.db".into()).to_string();
    assert!(exists.contains("--replace"), "{exists}");
    let corrupt = ImportError::Corrupt(vec!["row 3 missing".into()]).to_string();
    assert!(corrupt.contains("nothing was replaced"), "{corrupt}");
}

#[test]
fn quick_successive_replaces_do_not_collide() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = desktop_db(desktop.path(), 1);
    import_desktop(&source, data.path(), false).unwrap();
    // Several replaces within the same second each keep their own backup.
    let kept: Vec<PathBuf> = (0..3)
        .map(|_| {
            import_desktop(&source, data.path(), true)
                .unwrap()
                .previous_kept_as
                .unwrap()
        })
        .collect();
    let unique: std::collections::HashSet<_> = kept.iter().collect();
    assert_eq!(unique.len(), 3, "{kept:?}");
    assert!(kept.iter().all(|p| p.exists()));
}

#[test]
fn only_the_newest_replaced_backups_are_kept() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let source = desktop_db(desktop.path(), 1);
    import_desktop(&source, data.path(), false).unwrap();
    for _ in 0..(KEEP_REPLACED + 3) {
        import_desktop(&source, data.path(), true).unwrap();
    }
    let backups: Vec<String> = std::fs::read_dir(data.path())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("inventory.db.replaced-"))
        .collect();
    assert_eq!(backups.len(), KEEP_REPLACED, "{backups:?}");
}

#[test]
fn pruning_keeps_the_newest_by_time_and_counter() {
    let dir = tempfile::tempdir().unwrap();
    let names = [
        "inventory.db.replaced-20261101T100000.bak",
        "inventory.db.replaced-20261102T100000.bak",
        "inventory.db.replaced-20261102T100000-2.bak",
        "inventory.db.replaced-20261102T100000-10.bak",
        "inventory.db.replaced-20261102T100000-9.bak",
        "inventory.db",                // never touched
        "inventory-2026-11-02.db.bak", // core's daily backups are not ours to prune
    ];
    for n in names {
        std::fs::write(dir.path().join(n), "x").unwrap();
    }
    prune_backups(dir.path(), REPLACED, 2).unwrap();
    let mut left: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "inventory-2026-11-02.db.bak",
            "inventory.db",
            "inventory.db.replaced-20261102T100000-10.bak",
            "inventory.db.replaced-20261102T100000-9.bak",
        ]
    );
}

// ── --refresh: only the desktop tables are replaced ────────────────────────

/// A server database with a user, created by a plain import.
fn server_db_with_user(data: &Path, desktop: &Path, cards: usize) -> i64 {
    import_desktop(&desktop_db(desktop, cards), data, false).unwrap();
    let conn = open_writer(&inventory_db_in(data)).unwrap();
    crate::users::create(
        &conn,
        "aron",
        "Aron",
        "$hash",
        &crate::permissions::PermissionSet::all(),
        chrono::Utc::now(),
    )
    .unwrap()
}

#[test]
fn refresh_replaces_desktop_data_and_keeps_users() {
    let old_desktop = tempfile::tempdir().unwrap();
    let new_desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let user_id = server_db_with_user(data.path(), old_desktop.path(), 2);

    let report = refresh_desktop(&desktop_db(new_desktop.path(), 9), data.path()).unwrap();
    assert_eq!(report.inventory_rows, 9);
    assert_eq!(rows(&report.target), 9);
    let backup = report.previous_kept_as.expect("backup before refreshing");
    assert_eq!(rows(&backup), 2);

    let conn = Connection::open(&report.target).unwrap();
    let user = crate::users::find_by_id(&conn, user_id)
        .unwrap()
        .expect("user kept");
    assert_eq!(user.username, "aron");
    assert_eq!(
        migrations::get_meta(&conn, META_COPY_TAKEN_AT).unwrap(),
        Some(report.taken_at.clone())
    );
    let actions: Vec<String> = crate::audit::list(&conn, None, 10)
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert_eq!(actions, ["import.refresh", "import.desktop"]);
    assert!(
        leftovers(data.path()).is_empty(),
        "{:?}",
        leftovers(data.path())
    );
}

#[test]
fn refresh_brings_indexes_and_sequences_along() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 1);
    // A bulk lot in the fresh desktop DB: its AUTOINCREMENT counter must come along.
    let fresh = tempfile::tempdir().unwrap();
    let fresh_db = desktop_db(fresh.path(), 3);
    {
        let conn = Connection::open(&fresh_db).unwrap();
        conn.execute(
            "INSERT INTO bulk_lots (name, created_at, price) VALUES ('lot', '2026-11-01', 1.0)",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM bulk_lots", []).unwrap();
    }
    refresh_desktop(&fresh_db, data.path()).unwrap();

    let conn = Connection::open(inventory_db_in(data.path()).path()).unwrap();
    let fresh_conn = Connection::open(&fresh_db).unwrap();
    let schema = |c: &Connection| -> Vec<(String, String)> {
        let mut stmt = c
            .prepare(
                "SELECT type, name FROM sqlite_master WHERE name NOT LIKE 'srv\\_%' ESCAPE '\\'
                 AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY type, name",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(
        schema(&conn),
        schema(&fresh_conn),
        "same tables and indexes"
    );
    let seq = |c: &Connection| -> i64 {
        c.query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'bulk_lots'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(seq(&conn), seq(&fresh_conn), "ids are never reused");
    assert_eq!(
        conn.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
}

#[test]
fn refresh_needs_an_existing_database() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    assert!(matches!(
        refresh_desktop(&desktop_db(desktop.path(), 1), data.path()),
        Err(ImportError::NothingToRefresh(_))
    ));
}

#[test]
fn refresh_leaves_everything_as_it_was_when_the_source_is_bad() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 2);
    let target = data.path().join("inventory.db");
    let before = rows(&target);
    let junk = desktop.path().join("junk.db");
    std::fs::write(&junk, "definitely not a database file at all").unwrap();
    assert!(matches!(
        refresh_desktop(&junk, data.path()),
        Err(ImportError::NotAnInventoryDb(..))
    ));
    assert_eq!(rows(&target), before);
    assert!(
        leftovers(data.path()).is_empty(),
        "{:?}",
        leftovers(data.path())
    );
}

#[test]
fn refresh_refuses_a_folder_in_use() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 1);
    let _server = DataDirLock::acquire(data.path()).unwrap();
    assert!(matches!(
        refresh_desktop(&desktop_db(desktop.path(), 1), data.path()),
        Err(ImportError::Lock(LockError::InUse(_)))
    ));
}

#[test]
fn a_plain_import_is_logged_in_the_copy() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let report = import_desktop(&desktop_db(desktop.path(), 4), data.path(), false).unwrap();
    let conn = Connection::open(&report.target).unwrap();
    let entry = &crate::audit::list(&conn, None, 1).unwrap()[0];
    assert_eq!(
        (entry.actor.as_str(), entry.action.as_str()),
        ("cli", "import.desktop")
    );
    assert_eq!(entry.details["inventory_rows"], 4);
}

// ── Inventory versions and restoring a backup ─────────────────────────────

fn versions(conn: &Connection) -> Vec<(String, String)> {
    crate::inventory_import::recent_versions(conn, 20)
        .unwrap()
        .into_iter()
        .map(|v| (v.kind, v.category))
        .collect()
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// A pending preview and a kept import file, as an import on the server
/// leaves them.
fn server_import_state(conn: &Connection, user: i64) {
    conn.execute(
        "INSERT INTO srv_inventory_versions (category, created_at, kind, user_name)
         VALUES ('Magic', '2026-03-01T10:00:00Z', 'import', 'Aron')",
        [],
    )
    .unwrap();
    let version = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO srv_inventory_files (category, version_id, file_name, csv)
         VALUES ('Magic', ?1, 'inventory-report-Magic.csv', X'6162')",
        [version],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO srv_pending_imports
             (user_id, category, file_sha256, base_version, preview, created_at, expires_at)
         VALUES (?1, 'Magic', 'x', ?2, '{}', '2026-03-01T10:00:00Z', '2099-01-01T00:00:00Z')",
        rusqlite::params![user, version],
    )
    .unwrap();
}

#[test]
fn a_desktop_copy_is_a_new_inventory_version() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let user = server_db_with_user(data.path(), desktop.path(), 2);
    {
        let conn = Connection::open(inventory_db_in(data.path()).path()).unwrap();
        assert_eq!(versions(&conn), [("desktop_copy".into(), "Magic".into())]);
        server_import_state(&conn, user);
    }
    refresh_desktop(&desktop_db(desktop.path(), 3), data.path()).unwrap();
    let conn = Connection::open(inventory_db_in(data.path()).path()).unwrap();
    assert_eq!(versions(&conn)[0], ("desktop_copy".into(), "Magic".into()));
    assert_eq!(
        count(&conn, "srv_pending_imports"),
        0,
        "previews are outdated"
    );
    assert_eq!(
        count(&conn, "srv_inventory_files"),
        0,
        "the last import's piles no longer fit"
    );
}

#[test]
fn restore_puts_the_inventory_of_a_backup_back_and_keeps_the_rest() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let user = server_db_with_user(data.path(), desktop.path(), 2);
    let target = inventory_db_in(data.path()).path().to_path_buf();
    {
        let conn = Connection::open(&target).unwrap();
        server_import_state(&conn, user);
        conn.execute(
            "VACUUM INTO ?1",
            [data
                .path()
                .join("inventory.db.import-20260301T100000.bak")
                .to_string_lossy()
                .as_ref()],
        )
        .unwrap();
        // The bad import: everything gone, its file replaced.
        conn.execute("DELETE FROM inventory_cards", []).unwrap();
        conn.execute("UPDATE srv_inventory_files SET csv = X'00'", [])
            .unwrap();
    }
    let report = restore_inventory(
        &data.path().join("inventory.db.import-20260301T100000.bak"),
        data.path(),
    )
    .unwrap();
    assert_eq!(report.inventory_rows, 2);
    assert_eq!(report.categories, ["Magic"]);
    assert_eq!(
        rows(&report.previous_kept_as),
        0,
        "the state before is kept"
    );

    let conn = Connection::open(&target).unwrap();
    assert_eq!(rows(&target), 2);
    assert!(crate::users::find_by_id(&conn, user).unwrap().is_some());
    assert_eq!(versions(&conn)[0], ("restore".into(), "Magic".into()));
    assert_eq!(count(&conn, "srv_pending_imports"), 0);
    let csv: Vec<u8> = conn
        .query_row("SELECT csv FROM srv_inventory_files", [], |r| r.get(0))
        .unwrap();
    assert_eq!(csv, b"ab", "the backup's import file is back");
    let entry = &crate::audit::list(&conn, None, 1).unwrap()[0];
    assert_eq!(
        (entry.action.as_str(), entry.target.as_deref()),
        (
            "inventory.restored",
            Some("inventory.db.import-20260301T100000.bak")
        )
    );
    assert!(
        migrations::get_meta(&conn, META_COPY_TAKEN_AT)
            .unwrap()
            .is_some(),
        "the desktop-copy details stay"
    );
}

#[test]
fn restore_refuses_while_the_server_runs() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 1);
    let backup = data.path().join("copy.bak");
    std::fs::copy(inventory_db_in(data.path()).path(), &backup).unwrap();
    let _server = DataDirLock::acquire(data.path()).unwrap();
    assert!(matches!(
        restore_inventory(&backup, data.path()),
        Err(ImportError::Lock(LockError::InUse(_)))
    ));
}

#[test]
fn restore_refuses_files_that_are_not_databases() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 1);
    let bogus = data.path().join("bogus.bak");
    std::fs::write(&bogus, "not a database").unwrap();
    assert!(matches!(
        restore_inventory(&bogus, data.path()),
        Err(ImportError::NotAnInventoryDb(..))
    ));
    assert_eq!(rows(inventory_db_in(data.path()).path()), 1);
}

fn published_rules(data: &Path) -> repricing::Published {
    let conn = Connection::open(inventory_db_in(data).path()).unwrap();
    repricing::published(&conn).unwrap()
}

#[test]
fn the_desktop_ruleset_is_published_once() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    import_desktop(&desktop_db(desktop.path(), 1), data.path(), false).unwrap();
    let file = desktop.path().join("repricing_ruleset.json");
    let mut ruleset = Ruleset::starter();
    ruleset.name = "Desktop rules".to_string();
    ruleset.rules[0].action.percent = 5000.0;
    std::fs::write(&file, ruleset.to_json()).unwrap();

    let read = read_ruleset(&file).unwrap();
    assert_eq!(read.rules[0].action.percent, 1000.0, "sanitized");
    assert_eq!(
        publish_ruleset(&read, data.path()).unwrap(),
        RulesetImport::Published(1)
    );
    assert_eq!(
        publish_ruleset(&read, data.path()).unwrap(),
        RulesetImport::Unchanged(1)
    );
    let p = published_rules(data.path());
    assert_eq!((p.revision, p.ruleset.name.as_str()), (1, "Desktop rules"));
    assert_eq!(p.updated_by.as_deref(), Some("import-desktop"));
    let conn = Connection::open(inventory_db_in(data.path()).path()).unwrap();
    let entries = audit::list(&conn, None, 10).unwrap();
    let entry = entries
        .iter()
        .find(|e| e.action == action::REPRICING_PUBLISHED)
        .unwrap();
    assert_eq!(
        (entry.actor.as_str(), entry.details["source"].as_str()),
        ("cli", Some("desktop"))
    );
    drop(conn);

    // The starter rules are published too when the server never had any.
    let fresh = tempfile::tempdir().unwrap();
    import_desktop(&desktop_db(desktop.path(), 1), fresh.path(), false).unwrap();
    assert_eq!(
        publish_ruleset(&Ruleset::starter(), fresh.path()).unwrap(),
        RulesetImport::Published(1)
    );
}

#[test]
fn a_bad_ruleset_file_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("repricing_ruleset.json");
    std::fs::write(&file, "{\"nodes\": []}").unwrap();
    let err = read_ruleset(&file).unwrap_err().to_string();
    assert!(
        err.contains("not a repricing ruleset") && err.ends_with("nothing was imported"),
        "{err}"
    );
    std::fs::write(&file, vec![b' '; 1024 * 1024 + 1]).unwrap();
    assert!(read_ruleset(&file)
        .unwrap_err()
        .to_string()
        .contains("too large"));
    assert!(matches!(
        read_ruleset(&dir.path().join("missing.json")),
        Err(ImportError::Ruleset(_))
    ));
    // Never into a folder without a server database.
    let empty = tempfile::tempdir().unwrap();
    assert!(matches!(
        publish_ruleset(&Ruleset::starter(), empty.path()),
        Err(ImportError::NothingToRefresh(_))
    ));
    assert!(!inventory_db_in(empty.path()).path().exists());
}

// ── cutover: the desktop copy becomes the real database ─────────────────────

fn backups_of(dir: &Path, kind: &str) -> Vec<String> {
    let prefix = format!("inventory.db.{kind}-");
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(&prefix))
        .collect();
    names.sort();
    names
}

fn cutover_meta(path: &Path) -> Option<String> {
    migrations::get_meta(&Connection::open(path).unwrap(), META_CUTOVER_AT).unwrap()
}

#[test]
fn cutover_keeps_everything_and_marks_the_database_real() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let user = server_db_with_user(data.path(), desktop.path(), 3);
    let target = inventory_db_in(data.path()).path().to_path_buf();
    let (hash_before, taken_at) = {
        let conn = Connection::open(&target).unwrap();
        server_import_state(&conn, user);
        let token = crate::sessions::SessionToken::generate().unwrap();
        crate::sessions::create(&conn, &token, user, Some("test"), chrono::Utc::now()).unwrap();
        let hash: String = conn
            .query_row(
                "SELECT password_hash FROM srv_users WHERE id = ?1",
                [user],
                |r| r.get(0),
            )
            .unwrap();
        (
            hash,
            migrations::get_meta(&conn, META_COPY_TAKEN_AT)
                .unwrap()
                .unwrap(),
        )
    };

    let report = cutover(data.path()).unwrap();
    assert_eq!(report.users, ["aron"]);
    assert_eq!(report.inventory_rows, 3);
    assert_eq!(report.copy_taken_at, taken_at);
    assert_eq!(
        report.newest_data,
        Some((
            "Magic".into(),
            "2026-03-01T10:00:00Z".into(),
            "import".into()
        ))
    );
    assert_eq!(cutover_meta(&target), Some(report.at.clone()));

    let conn = Connection::open(&target).unwrap();
    let hash_after: String = conn
        .query_row(
            "SELECT password_hash FROM srv_users WHERE id = ?1",
            [user],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(hash_after, hash_before, "the account stays as it is");
    assert_eq!(
        count(&conn, "srv_user_permissions"),
        crate::permissions::Permission::ALL.len() as i64
    );
    assert_eq!(
        count(&conn, "srv_sessions"),
        1,
        "logged-in users stay logged in"
    );
    assert_eq!(
        count(&conn, "srv_inventory_files"),
        1,
        "the server's import stays"
    );
    assert_eq!(count(&conn, "srv_pending_imports"), 1);
    assert_eq!(rows(&target), 3);
    let entry = &crate::audit::list(&conn, None, 1).unwrap()[0];
    assert_eq!(
        (entry.action.as_str(), entry.actor.as_str()),
        ("server.cutover", "cli")
    );
    assert_eq!(entry.details["users"], 1);
    assert_eq!(entry.details["newest_data"]["kind"], "import");

    // The backup is the database as it was: no cutover yet.
    assert_eq!(
        report.kept_as.file_name().unwrap().to_string_lossy(),
        backups_of(data.path(), BEFORE_CUTOVER)[0]
    );
    assert_eq!(cutover_meta(&report.kept_as), None);
    assert_eq!(rows(&report.kept_as), 3);
}

#[test]
fn cutover_happens_only_once() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 1);
    let first = cutover(data.path()).unwrap();
    let again = cutover(data.path());
    assert!(
        matches!(&again, Err(ImportError::AlreadyCutOver(at)) if *at == first.at),
        "{again:?}"
    );
    assert_eq!(
        backups_of(data.path(), BEFORE_CUTOVER).len(),
        1,
        "no backup for a refused cutover"
    );
    assert!(again
        .unwrap_err()
        .to_string()
        .contains("nothing was changed"));
}

#[test]
fn cutover_needs_a_desktop_copy() {
    let data = tempfile::tempdir().unwrap();
    let missing = cutover(data.path());
    assert!(
        matches!(missing, Err(ImportError::NoDatabase(_))),
        "{missing:?}"
    );
    assert!(!inventory_db_in(data.path()).path().exists());

    // A server that started empty (`serve --create-empty`) has no copy.
    drop(open_writer(&inventory_db_in(data.path())).unwrap());
    let empty = cutover(data.path());
    assert!(
        matches!(empty, Err(ImportError::NotADesktopCopy(_))),
        "{empty:?}"
    );
    assert_eq!(cutover_meta(inventory_db_in(data.path()).path()), None);
    assert!(backups_of(data.path(), BEFORE_CUTOVER).is_empty());
}

#[test]
fn cutover_refuses_while_the_server_runs() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 1);
    let _server = DataDirLock::acquire(data.path()).unwrap();
    assert!(matches!(
        cutover(data.path()),
        Err(ImportError::Lock(LockError::InUse(_)))
    ));
    assert_eq!(cutover_meta(inventory_db_in(data.path()).path()), None);
}

#[test]
fn cutover_refuses_a_damaged_database() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 400);
    let target = inventory_db_in(data.path()).path().to_path_buf();
    let mut bytes = std::fs::read(&target).unwrap();
    let page = 4096;
    assert!(bytes.len() > 4 * page, "test database needs several pages");
    let start = bytes.len() / page / 2 * page;
    bytes[start..start + page].fill(0xA5);
    std::fs::write(&target, bytes).unwrap();

    let result = cutover(data.path());
    assert!(
        matches!(
            result,
            Err(ImportError::Damaged(_) | ImportError::Sqlite(_))
        ),
        "{result:?}"
    );
    assert!(backups_of(data.path(), BEFORE_CUTOVER).is_empty());
}

#[test]
fn after_the_cutover_the_desktop_data_never_overwrites_the_database() {
    let old_desktop = tempfile::tempdir().unwrap();
    let new_desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), old_desktop.path(), 2);
    cutover(data.path()).unwrap();
    let target = inventory_db_in(data.path()).path().to_path_buf();
    let source = desktop_db(new_desktop.path(), 7);

    for result in [
        import_desktop(&source, data.path(), true),
        refresh_desktop(&source, data.path()),
    ] {
        let err = result.unwrap_err();
        assert!(matches!(err, ImportError::RealDatabase(..)), "{err:?}");
        assert!(err.to_string().contains("restore-inventory"), "{err}");
    }
    // Without --replace the old message still says what to pass.
    assert!(matches!(
        import_desktop(&source, data.path(), false),
        Err(ImportError::TargetExists(_))
    ));
    assert_eq!(rows(&target), 2, "nothing was imported");
    assert!(
        backups_of(data.path(), REPLACED).is_empty(),
        "nothing was replaced"
    );
    assert!(
        leftovers(data.path()).is_empty(),
        "{:?}",
        leftovers(data.path())
    );
}

#[test]
fn after_the_cutover_only_server_backups_are_restored() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 2);
    let report = cutover(data.path()).unwrap();
    let target = inventory_db_in(data.path()).path().to_path_buf();

    let other = tempfile::tempdir().unwrap();
    let desktop_file = desktop_db(other.path(), 5);
    let refused = restore_inventory(&desktop_file, data.path());
    assert!(
        matches!(refused, Err(ImportError::NotAServerBackup(_))),
        "{refused:?}"
    );
    assert_eq!(rows(&target), 2);
    assert!(backups_of(data.path(), REPLACED).is_empty());

    // A backup of the server database (here: the one taken at the cutover)
    // still works, and the database stays the real one.
    Connection::open(&target)
        .unwrap()
        .execute("DELETE FROM inventory_cards", [])
        .unwrap();
    restore_inventory(&report.kept_as, data.path()).unwrap();
    assert_eq!(rows(&target), 2);
    assert_eq!(cutover_meta(&target), Some(report.at));
}

#[test]
fn before_the_cutover_a_desktop_file_can_still_be_restored() {
    let desktop = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    server_db_with_user(data.path(), desktop.path(), 2);
    let other = tempfile::tempdir().unwrap();
    let desktop_file = desktop_db(other.path(), 5);
    restore_inventory(&desktop_file, data.path()).unwrap();
    assert_eq!(rows(inventory_db_in(data.path()).path()), 5);
}
