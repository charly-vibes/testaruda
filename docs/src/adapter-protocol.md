# Adapter Protocol

Language adapters are long-lived subprocesses that communicate with testaruda
using one JSON object per line over stdin/stdout. Adapters must reserve stdout
for protocol responses and write diagnostics to stderr. The core waits up to 30
seconds for each response unless the caller supplies another timeout.

## Handshake

```text
testaruda → adapter: {"command": "handshake"}
adapter → testaruda: {"ok":true,"result":{"name":"python-adapter","version":"0.1.0","protocol":1,"languages":["python"],"granularity":"file","capabilities":{"symbol_model_complete":false,"fingerprinting":true,"runtime_edges":false}}}
```

The core rejects adapters whose `protocol` is not `1`. Capability fields are:

| Capability | Meaning | Default |
|---|---|---|
| `symbol_model_complete` | Symbol edges completely model the language dependency graph | `false` |
| `fingerprinting` | Adapter implements content fingerprinting | `true` |
| `runtime_edges` | Adapter can extract runtime dependency edges | `false` |

## Commands

| Command | Request | Success payload |
|---|---|---|
| `handshake` | `{"command":"handshake"}` | `result`: name, version, protocol, languages, granularity, capabilities |
| `discover` | `{"command":"discover"}` | `result`: array of `{node_id, suite_kind, file}` |
| `static-deps` | `{"command":"static-deps","params":{"changed_files":[...]}}` | Top-level `candidates`, `edges`, `unresolved`, `symbol_edges`, `source_edges`, and `test_unresolved` arrays |
| `fingerprint` | `{"command":"fingerprint","params":{"files":[...]}}` | Top-level `fingerprints` array of `{file, fingerprint, symbol}` |
| `run-args` | `{"command":"run-args","params":{"selected":[...]}}` | `result`: `{runner_args, collection_path}` |
| `ingest` | `{"command":"ingest","params":{"run_output":"..."}}` | `result`: `{runtime_edges, per_test_results, external_inputs}` |

Dependency edges have this shape:

```json
{"from":"test node ID","to":"content path","weight":1000000,"origin":"static"}
```

`weight` is an integer confidence in parts per million. `origin` is `static`,
`runtime`, or `manual`. Per-test ingestion results contain `test_id`, `outcome`,
and optional `duration_ms` and `error_text` fields.

### Source-to-source edges (testaruda-kqf2, testaruda-xbip)

Beyond test→file `edges`, adapters that resolve source-file imports return
`source_edges` — file→file dependency links:

```json
{"from":"src/a.py","to":"src/b.py","status":"resolved","reason":"import of 'b' resolved to src/b.py","weight":1000000,"origin":"static"}
```

`status` classifies the link so consumers can distinguish "no edge" (the
pair is absent) from "unknown":

- `resolved` — `to` is a project file path the import maps to;
- `external` — `to` is a third-party/stdlib module name, genuinely unrelated;
- `unresolved` — `to` is a module name that looks internal but maps to no
  project file. Unresolved is "unknown", never "no dependency": the engine
  over-approximates on changes to that module (TIA-SAFE-004).

Adapters also return `test_unresolved` — test→module links they could not
resolve to a file (`from` is a test node ID, `to` the module name, `status`
always `unresolved`). Both arrays are optional: engines treat a missing
array as empty, so adapters predating the fields stay compatible.

## Errors and lifecycle

Adapters report command errors as a single line:

```json
{"ok":false,"error":"human-readable message"}
```

Malformed JSON, an explicit error response, timeout, and protocol version
mismatch are fatal to the current adapter connection. Early EOF is observed as
a timeout. A missing `result` is fatal for `handshake`, `run-args`, and `ingest`;
missing arrays from `discover`, `static-deps`, or `fingerprint` are treated as
empty. The core starts with `handshake`, may issue multiple commands, and
terminates the subprocess when the connection is dropped.

See TIA-ADAPT-001 through TIA-ADAPT-013 in the specification.
