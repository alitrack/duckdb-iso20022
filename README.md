# duckdb-iso20022

**SWIFT MT / ISO 20022 MX payment messages, in SQL.** Sniff the MT type, read any
tagged field of an MT103/MT202, pull out the exact `:32A:` interbank settled
amount (comma-normalized, never a float), and run structural validation — right
in DuckDB, no external SWIFT tooling.

Built with the [quack-rs] C-API extension template. The engine (`iso20022_core/`)
is a verbatim port of the pure-compute core of Query-farm's `vgi-iso20022` worker
(MIT) — a SWIFT **MT** (MT103/202/940/942) + ISO 20022 **MX** (pacs/pain/camt)
parser with no I/O, no network, no Arrow — with only the Arrow IPC transport
swapped for direct C-API vector I/O.

```sql
INSTALL 'iso20022' FROM 'target/release/iso20022.duckdb_extension';
LOAD 'iso20022';

SELECT iso20022_mt_type('{1:F01X}{2:I103X}{4:\n:20:R\n:32A:260101EUR1234,56\n-}')
-- MT103

SELECT iso20022_mt103_field('{…:50K:/123\nACME CORP…}', '50K')   -- /123\nACME CORP
SELECT iso20022_mt103_amount('{…:32A:260101EUR1234,56…}')        -- 1234.56
SELECT iso20022_validate_ok('{…}')                               -- true
SELECT iso20022_validate_errors('{…}')                           -- [ … ] (empty/NULL when ok)
```

## Functions

| Function | Returns | Notes |
|----------|---------|-------|
| `iso20022_mt_type(content)` | `VARCHAR` | The `{2:I103…}` / `{2:O202…}` block type → `MT103` / `MT202` (first char + 3-digit code); `NULL` when not an MT. |
| `iso20022_mt103_field(content, tag)` | `VARCHAR` | Raw value of a tagged MT103/MT202 B-block field (e.g. `50K`, `20`); prefix match, first occurrence; `NULL` when absent / not MT / NULL arg. |
| `iso20022_mt103_amount(content)` | `VARCHAR` | The exact `:32A:` settled amount as a canonical decimal string (comma→dot, `rust_decimal`, no float); `NULL` when `:32A:` absent/unparseable. |
| `iso20022_validate_ok(content)` | `BOOLEAN` | `true` when the message passes structural validation (MT or MX); total — never errors. |
| `iso20022_validate_errors(content)` | `LIST(VARCHAR)` | The validation error strings (e.g. `MT001: missing mandatory tag :23B: for MT103`); an unrecognized input yields `[STRUCT001: unrecognized message …]`; `NULL` when the message is clean. |

`content` is a VARCHAR holding the raw message (MT B-block text or MX XML).

## Semantics

- **Sniffing is total** — anything that is not a recognizable MT/MX message
  yields `NULL` (type/field/amount) or `false`/`NULL` (validation), never a SQL
  error.
- **Money is exact** — the `:32A:` amount parses via `rust_decimal`
  (comma-normalized) and is returned as its canonical string, so MT↔MX
  amount-equality joins are byte-exact with no float drift.
- A **LIST row** is capped (4096 errors); an overflowing row is a clean error.

## Deferred (documented)

The worker's **9 table** functions (`mt103`, `mt202`, `mt940`, `mt942`,
`pacs002`, `pacs008`, `pain001`, `camt053`, `camt054`, plus `scan`) read a
**file path / glob source** (the VGI host exposes files; a loadable extension
has no such surface) and return nested-STRUCT / LIST-of-STRUCT columns. The
underlying `iso20022_core` parse is fully available in-process — the scalars
above reuse it — but the file-glob tables are not ported in v1. The MX-only
tables (pacs/pain/camt) additionally need the full XML row projection.

## Building

```bash
make            # requires a local duckdb build (see the quack-rs template)
make test       # SQL-level integration tests (LOAD the built extension in-memory)
```

[quack-rs]: https://github.com/duckdb/quack-rs
