//! SQL-level integration tests: LOAD the built `.duckdb_extension` into a real
//! in-memory DuckDB and exercise the full function surface (5 scalars).
//!
//! Run: `cargo test --release` (after the cdylib is built and stamped to
//! `target/release/iso20022.duckdb_extension`).
//!
//! Bundled test DuckDB is v1.1.0. The MT103 message is passed as a VARCHAR
//! literal (real newlines inside the SQL string are legal in DuckDB).

use quack_rs::testing::InMemoryDb;

fn db() -> InMemoryDb {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/release/iso20022.duckdb_extension");
    assert!(path.exists(), "build first: make release -> {path:?}");
    let d = InMemoryDb::open_unsigned().expect("open in-memory db");
    d.execute_batch(&format!("LOAD '{}'", path.display()))
        .expect("load extension");
    d
}

/// A well-formed MT103 (has :20: :23B: :32A: :50K: :59:) — validates clean.
fn mt103() -> &'static str {
    "{1:F01X}{2:I103X}{4:\n:20:R\n:23B:103\n:32A:260101EUR1234,56\n:50K:/123\nACME CORP\n:59:/999\nBEN CO\n-}"
}

#[test]
fn mt_type() {
    let d = db();
    let t: String = d
        .query_one(&format!("SELECT iso20022_mt_type('{m}')", m = mt103()))
        .unwrap();
    assert_eq!(t, "MT103");

    // Not SWIFT -> NULL.
    let nul: Option<String> = d.query_one("SELECT iso20022_mt_type('nope')").unwrap();
    assert!(nul.is_none());
}

#[test]
fn mt103_field() {
    let d = db();
    let f50k: String = d
        .query_one(&format!(
            "SELECT iso20022_mt103_field('{m}', '50K')", m = mt103()
        ))
        .unwrap();
    assert_eq!(f50k, "/123\nACME CORP");

    let f20: String = d
        .query_one(&format!("SELECT iso20022_mt103_field('{m}', '20')", m = mt103()))
        .unwrap();
    assert_eq!(f20, "R");

    // Absent tag -> NULL.
    let absent: Option<String> = d
        .query_one(&format!(
            "SELECT iso20022_mt103_field('{m}', '99Z')", m = mt103()
        ))
        .unwrap();
    assert!(absent.is_none());

    // NULL arg -> NULL.
    let nul: Option<String> = d
        .query_one(&format!(
            "SELECT iso20022_mt103_field('{m}', NULL)", m = mt103()
        ))
        .unwrap();
    assert!(nul.is_none());
}

#[test]
fn mt103_amount() {
    let d = db();
    // Comma decimal separator normalized to an exact decimal string.
    let amt: String = d
        .query_one(&format!(
            "SELECT iso20022_mt103_amount('{m}')", m = mt103()
        ))
        .unwrap();
    assert_eq!(amt, "1234.56");

    // Absent :32A: -> NULL.
    let no32a = "{1:F01X}{2:I103X}{4:\n:20:R\n:23B:103\n-}";
    let nul: Option<String> = d
        .query_one(&format!(
            "SELECT iso20022_mt103_amount('{m}')", m = no32a
        ))
        .unwrap();
    assert!(nul.is_none());
}

#[test]
fn validate() {
    let d = db();
    // The full message validates clean -> ok, NULL error list.
    let ok: bool = d
        .query_one(&format!(
            "SELECT iso20022_validate_ok('{m}')", m = mt103()
        ))
        .unwrap();
    assert!(ok, "clean message should validate ok");

    let verr: Option<String> = d
        .query_one(&format!(
            "SELECT array_to_string(iso20022_validate_errors('{m}'), chr(124))", m = mt103()
        ))
        .unwrap();
    assert!(verr.is_none(), "clean message should have NULL errors, got: {verr:?}");

    // A message missing mandatory :23B: and :59: is not ok, with both errors.
    let min = "{1:F01X}{2:I103X}{4:\n:20:R\n:32A:260101EUR1234,56\n:50K:/123\nACME CORP\n-}";
    let bad: bool = d
        .query_one(&format!(
            "SELECT iso20022_validate_ok('{m}')", m = min
        ))
        .unwrap();
    assert!(!bad, "message missing :23B:/:59: should not validate");

    let errs: String = d
        .query_one(&format!(
            "SELECT array_to_string(iso20022_validate_errors('{m}'), chr(124))", m = min
        ))
        .unwrap();
    assert!(errs.contains("23B"), "missing :23B: error, got: {errs}");
    assert!(errs.contains("59"), "missing :59: error, got: {errs}");

    // Not SWIFT -> false, with an "unrecognized" error (never NULL).
    let nop: bool = d.query_one("SELECT iso20022_validate_ok('nope')").unwrap();
    assert!(!nop);
    let errs2: String = d
        .query_one("SELECT array_to_string(iso20022_validate_errors('nope'), chr(124))")
        .unwrap();
    assert!(
        errs2.contains("unrecognized"),
        "non-message should report unrecognized, got: {errs2}"
    );
}
