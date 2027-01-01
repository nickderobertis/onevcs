//! The GitHub the workload's reads ask: it answers each request from a file, after as long as
//! it is told to take, and notes it was asked.
//!
//! Compiled by `rustc` as the workload runs, never by cargo, and `std` only for that reason.
//! `HISTORY_GITHUB` is a directory: `delay` holds the milliseconds an answer takes, `asked` a
//! line for each request, `refuse-graphql` where GraphQL is refused, and every other file the
//! body answering the request it is named for. A branch nothing answers for has nothing open.

use std::io::Write as _;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let here = PathBuf::from(std::env::var_os("HISTORY_GITHUB").expect("HISTORY_GITHUB"));
    let read = |name: &str| std::fs::read_to_string(here.join(name)).ok();
    let path = args.get(1).cloned().unwrap_or_default();
    let head = args.iter().find_map(|word| word.strip_prefix("head="));
    let name = match head {
        Some(head) => format!("open from {head}"),
        None => path.clone(),
    };
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(here.join("asked"))
        .and_then(|mut asked| asked.write_all(format!("{} {name}\n", args[0]).as_bytes()))
        .expect("the note of what was asked");
    let delay = read("delay").map_or(0, |text| text.trim().parse().expect("milliseconds"));
    std::thread::sleep(std::time::Duration::from_millis(delay));
    if path == "graphql" && here.join("refuse-graphql").exists() {
        eprintln!("GraphQL: this credential may not ask that");
        std::process::exit(1);
    }
    let named: String = name
        .chars()
        .map(|letter| if letter.is_ascii_alphanumeric() { letter } else { '_' })
        .collect();
    let body = read(&named).unwrap_or_else(|| match path.as_str() {
        "graphql" => NOTHING_OPEN.to_owned(),
        _ => "[]".to_owned(),
    });
    if args.iter().any(|word| word == "--include") {
        print!("HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n");
    }
    println!("{body}");
}

const NOTHING_OPEN: &str = r#"{"data":{"rateLimit":{"cost":1},"repository":{"defaultBranchRef":{"name":"main"},"rulesets":{"pageInfo":{"hasNextPage":false},"nodes":[]},"branchProtectionRules":{"pageInfo":{"hasNextPage":false},"nodes":[]},"pullRequests":{"pageInfo":{"hasNextPage":false},"nodes":[]}}}}"#;
