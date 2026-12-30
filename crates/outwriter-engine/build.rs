use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=migrations");

    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set");
    let migrations_dir = Path::new(&manifest_dir).join("migrations");

    let mut entries = Vec::new();
    let dir_entries = fs::read_dir(&migrations_dir).expect("failed to read migrations directory");
    for entry in dir_entries {
        let entry = entry.expect("failed to read migration directory entry");
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy().into_owned();
        let Some((version_str, rest)) = file_name.split_once('_') else {
            continue;
        };
        if !rest.ends_with(".sql") {
            continue;
        }
        let version: i64 = version_str.parse().unwrap_or_else(|e| {
            panic!("invalid migration version prefix in {file_name:?}: {e}");
        });

        let (migration_type_expr, suffix) = if rest.ends_with(".up.sql") {
            ("crate::sqlx::migrate::MigrationType::ReversibleUp", ".up.sql")
        } else if rest.ends_with(".down.sql") {
            ("crate::sqlx::migrate::MigrationType::ReversibleDown", ".down.sql")
        } else {
            ("crate::sqlx::migrate::MigrationType::Simple", ".sql")
        };

        let description = rest.trim_end_matches(suffix).replace('_', " ");
        let sql = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read migration {file_name:?}: {e}"));
        let no_tx = sql.starts_with("-- no-transaction");

        println!("cargo:rerun-if-changed=migrations/{file_name}");
        entries.push((version, description, migration_type_expr, file_name, no_tx));
    }

    entries.sort_by_key(|(version, _, _, _, _)| *version);

    let out_dir = env::var("OUT_DIR").expect("OUT_DIR must be set");
    let dest_path = Path::new(&out_dir).join("embedded_migrations.rs");
    let mut out = fs::File::create(&dest_path).expect("failed to create embedded_migrations.rs");

    writeln!(
        out,
        "pub(crate) fn embedded_migrator() -> crate::sqlx::migrate::Migrator {{"
    )
    .unwrap();
    writeln!(out, "    let migrations = vec![").unwrap();
    for (version, description, migration_type_expr, file_name, no_tx) in entries {
        writeln!(out, "        crate::sqlx::migrate::Migration::new(").unwrap();
        writeln!(out, "            {version}_i64,").unwrap();
        writeln!(
            out,
            "            ::std::borrow::Cow::Borrowed({description:?}),"
        )
        .unwrap();
        writeln!(out, "            {migration_type_expr},").unwrap();
        writeln!(
            out,
            "            ::std::borrow::Cow::Borrowed(include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/migrations/\", {file_name:?}))),"
        )
        .unwrap();
        writeln!(out, "            {no_tx},").unwrap();
        writeln!(out, "        ),").unwrap();
    }
    writeln!(out, "    ];").unwrap();
    writeln!(out, "    crate::sqlx::migrate::Migrator {{").unwrap();
    writeln!(
        out,
        "        migrations: ::std::borrow::Cow::Owned(migrations),"
    )
    .unwrap();
    writeln!(out, "        ..crate::sqlx::migrate::Migrator::DEFAULT").unwrap();
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}}").unwrap();
}
