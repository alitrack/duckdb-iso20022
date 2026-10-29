// DuckDB loadable extension: SWIFT MT / ISO 20022 MX payment-message inspection,
// in SQL — MT type code, MT103 tag fields, the exact `:32A:` settled amount, and
// structural validation, in DuckDB with no external SWIFT tooling.
//
// Thin quack-rs binding layer over `iso20022_core` (verbatim from Query-farm's
// vgi-iso20022 worker core crate, MIT — a pure-compute SWIFT MT / ISO 20022 MX
// parser; no I/O, no network, no Arrow). Only the Arrow IPC transport was
// replaced with direct C-API vector I/O.
//
// Function surface (v1 — scalars, no file/glob source):
//
//   iso20022_mt_type(content)          -> VARCHAR   `{2:I103…}`/`{2:O202…}` first
//                                                          char + 3-digit type, NULL if none
//   iso20022_mt103_field(content, tag) -> VARCHAR   raw value of a tagged MT103/202
//                                                          field (e.g. tag '50K'), NULL if absent
//   iso20022_mt103_amount(content)     -> VARCHAR   the exact `:32A:` settled amount as
//                                                          a canonical decimal string
//   iso20022_validate_ok(content)      -> BOOLEAN   true when the message passes structural
//                                                          validation (MT or MX), total
//   iso20022_validate_errors(content)  -> LIST(VARCHAR)  the validation error strings (empty if ok)
//
// `content` is a VARCHAR holding the raw message text (MT B-block or MX XML).
// Sniffing is total: anything that is not a recognizable MT/MX message yields
// NULL (type/field/amount) or `false`/empty (validation) — never a SQL error.
// The `:32A:` amount is parsed with `rust_decimal` (comma-normalized), so it is
// an exact decimal with no float drift; we return its canonical string.

use quack_rs::connection::{Connection, Registrar};
use quack_rs::error::ExtensionError;
use quack_rs::scalar::{ScalarFunctionBuilder, ScalarFunctionInfo};
use quack_rs::types::{LogicalType, TypeId};
use quack_rs::vector::{ListBuilder, VectorReader, VectorWriter};

use iso20022_core::mt::{self, block};
use iso20022_core::sniff;
use iso20022_core::validate;

const MAX_ERRORS_PER_CALL: usize = 4096;

/// Read a content cell (VARCHAR) into bytes. Returns None when the row is NULL.
/// The param is registered as Varchar, so callers pass VARCHAR text; BLOB
/// callers CAST to VARCHAR.
unsafe fn content_bytes(value: &VectorReader, row: usize) -> Option<Vec<u8>> {
    if !value.is_valid(row) {
        return None;
    }
    Some(value.read_str(row).as_bytes().to_vec())
}

// ─────────────────────────────────────────────────────────────────────────────
// iso20022_mt_type(content) -> VARCHAR
// ─────────────────────────────────────────────────────────────────────────────

quack_rs::scalar_callback!(mt_type_fn, |_info, input, output| {
    unsafe {
        let value = VectorReader::new(input, 0);
        let row_count = value.row_count();
        let mut writer = VectorWriter::new(output);
        for row in 0..row_count {
            match content_bytes(&value, row) {
                Some(bytes) => match sniff::mt_type_label(&bytes) {
                    Some(t) => writer.write_varchar(row, &t),
                    None => writer.set_null(row),
                },
                None => writer.set_null(row),
            }
        }
    }
});

// ─────────────────────────────────────────────────────────────────────────────
// iso20022_mt103_field(content, tag) -> VARCHAR
// Raw value of a tagged MT103/MT202 B-block field. `tag` is a plain tag such
// as '50K' or '20' (prefix match, first occurrence). NULL when the message is
// not an MT, the tag is absent, or either arg is NULL.
// ─────────────────────────────────────────────────────────────────────────────

quack_rs::scalar_callback!(mt103_field_fn, |_info, input, output| {
    unsafe {
        let content = VectorReader::new(input, 0);
        let tag = VectorReader::new(input, 1);
        let row_count = content.row_count();
        let mut writer = VectorWriter::new(output);
        for row in 0..row_count {
            let v = match (content_bytes(&content, row), tag.is_valid(row)) {
                (Some(bytes), true) => {
                    let text = String::from_utf8_lossy(&bytes);
                    let t = tag.read_str(row).trim().to_string();
                    let b4 = block::parse(&text);
                    mt::raw_tag(&b4, &t)
                }
                _ => None,
            };
            match v {
                Some(s) => writer.write_varchar(row, &s),
                None => writer.set_null(row),
            }
        }
    }
});

// ─────────────────────────────────────────────────────────────────────────────
// iso20022_mt103_amount(content) -> VARCHAR
// The exact `:32A:` settled amount as a canonical decimal string (rust_decimal,
// comma-normalized — no float). NULL when `:32A:` is absent/unparseable.
// ─────────────────────────────────────────────────────────────────────────────

quack_rs::scalar_callback!(mt103_amount_fn, |_info, input, output| {
    unsafe {
        let value = VectorReader::new(input, 0);
        let row_count = value.row_count();
        let mut writer = VectorWriter::new(output);
        for row in 0..row_count {
            let v = match content_bytes(&value, row) {
                Some(bytes) => {
                    let text = String::from_utf8_lossy(&bytes);
                    let b4 = block::parse(&text);
                    b4.first("32A")
                        .map(mt::field::parse_32a)
                        .and_then(|a| a.amount)
                        .map(|d| d.to_string())
                }
                None => None,
            };
            match v {
                Some(s) => writer.write_varchar(row, &s),
                None => writer.set_null(row),
            }
        }
    }
});

// ─────────────────────────────────────────────────────────────────────────────
// iso20022_validate_ok(content) -> BOOLEAN
// ─────────────────────────────────────────────────────────────────────────────

quack_rs::scalar_callback!(validate_ok_fn, |_info, input, output| {
    unsafe {
        let value = VectorReader::new(input, 0);
        let row_count = value.row_count();
        let mut writer = VectorWriter::new(output);
        for row in 0..row_count {
            match content_bytes(&value, row) {
                Some(bytes) => writer.write_bool(row, validate::validate(&bytes).ok),
                None => writer.set_null(row),
            }
        }
    }
});

// ─────────────────────────────────────────────────────────────────────────────
// iso20022_validate_errors(content) -> LIST(VARCHAR)
// ─────────────────────────────────────────────────────────────────────────────

quack_rs::scalar_callback!(validate_errors_fn, |info, input, output| {
    unsafe {
        let value = VectorReader::new(input, 0);
        let row_count = value.row_count();
        let fn_info = ScalarFunctionInfo::new(info);
        let mut builder = ListBuilder::new(output).with_element_limit(MAX_ERRORS_PER_CALL);
        for row in 0..row_count {
            let errs: Vec<String> = match content_bytes(&value, row) {
                Some(bytes) => validate::validate(&bytes).errors,
                None => Vec::new(),
            };
            if errs.is_empty() {
                builder.push_row(row, 0, |_, _| {});
                VectorWriter::from_vector(output).set_null(row);
            } else {
                let n = errs.len();
                builder.push_row(row, n, |w, base| {
                    for (i, s) in errs.iter().enumerate() {
                        w.write_str(base + i, s.as_str());
                    }
                });
            }
        }
        if builder.overflowed() {
            fn_info.set_error(&format!(
                "iso20022_validate_errors: a row produced more than {MAX_ERRORS_PER_CALL} errors"
            ));
        }
    }
});

// ─────────────────────────────────────────────────────────────────────────────
// Registration + entry point
// ─────────────────────────────────────────────────────────────────────────────

unsafe fn register_all(con: &Connection) -> Result<(), ExtensionError> {
    con.register_scalar(
        ScalarFunctionBuilder::new("iso20022_mt_type")
            .param(TypeId::Varchar)
            .returns(TypeId::Varchar)
            .function(mt_type_fn),
    )?;

    con.register_scalar(
        ScalarFunctionBuilder::new("iso20022_mt103_field")
            .param(TypeId::Varchar)
            .param(TypeId::Varchar)
            .returns(TypeId::Varchar)
            .function(mt103_field_fn),
    )?;

    con.register_scalar(
        ScalarFunctionBuilder::new("iso20022_mt103_amount")
            .param(TypeId::Varchar)
            .returns(TypeId::Varchar)
            .function(mt103_amount_fn),
    )?;

    con.register_scalar(
        ScalarFunctionBuilder::new("iso20022_validate_ok")
            .param(TypeId::Varchar)
            .returns(TypeId::Boolean)
            .function(validate_ok_fn),
    )?;

    con.register_scalar(
        ScalarFunctionBuilder::new("iso20022_validate_errors")
            .param(TypeId::Varchar)
            .returns_logical(LogicalType::list(TypeId::Varchar))
            .function(validate_errors_fn),
    )?;

    Ok(())
}

quack_rs::entry_point_v2!(iso20022_init_c_api, |con| register_all(con));
