# onevcs-usage-report

Where a window of GitHub quota went: the report `onevcs usage report` prints, from the
records [`onevcs-usage`](https://crates.io/crates/onevcs-usage) keeps.

`report()` answers a `ReportRequest` with a `Report`, which serialises as a versioned JSON
object and displays as text. The program that calls it implements `Host`: how to send a
request, which repositories are registered, and how to take a lock. To run a report, install
[`onevcs`](https://crates.io/crates/onevcs), which is that program.

```console
cargo add onevcs-usage-report
```
