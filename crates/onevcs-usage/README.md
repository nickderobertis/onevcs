# onevcs-usage

The record every tool writes for a GitHub request it makes, and the local store those
records are kept in. Writers and readers both build against `onevcs_usage::Record`, so
one tool's calls can be added to another's.

Records stay on the machine, or in the CI job, that made the requests. This crate makes
no request, and a record never holds a token, an argument, a query value or a body.

```console
cargo add onevcs-usage
```

Fill a `Record` in after a request and hand it to `record()`, which appends one line of
at most 4,096 bytes to the store and never fails its caller. `machine()`, `ci()` and
`rate_limit_source()` answer the fields every writer must fill in alike; `record()`
itself fills in the labels and the manager session.

```rust,ignore
let calls = onevcs_usage::with_labels(&[("onevcs.command", "publish")], || publish());

let mut child = std::process::Command::new("gh");
child.envs(onevcs_usage::child_env()); // its records carry the same labels and session

let root = onevcs_usage::root().expect("a store");
for record in onevcs_usage::read(&root, from, to) { /* … */ }
```

The record's JSON Schema is [`schema/record.v1.json`](schema/record.v1.json). The store's
layout and each environment variable are in the crate's documentation.
