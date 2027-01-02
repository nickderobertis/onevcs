//! One process asking what a driver or a host listing asks of history, for the workload to
//! time and to trace: a release program, because what is measured is the library's own reading.
//!
//! Its one argument names a file holding the questions in order, a JSON list of
//! `["landings", repository, branch...]`, `["events", session, polls]`,
//! `["holders", repository]` and `["holders-of", repository...]`. It prints each answer as it
//! comes.

use onevcs::{EventStream, SessionToken};

fn main() {
    let path = std::env::args().nth(1).expect("the file of questions");
    let asked = std::fs::read(path).expect("the questions");
    let asked: Vec<Vec<String>> = serde_json::from_slice(&asked).expect("a list of questions");
    for question in &asked {
        let words: Vec<&str> = question.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["landings", repository, branches @ ..] => {
                let landed =
                    onevcs::landing_statuses(branches, repository).expect("a landing read");
                for (branch, landed) in branches.iter().zip(landed) {
                    println!("{repository} {branch} {landed:?}");
                }
            }
            ["events", session, polls] => {
                let session = SessionToken((*session).to_owned());
                let mut stream = EventStream::open(&session).expect("the session's stream");
                for _ in 0..polls.parse::<usize>().expect("a number of polls") {
                    println!("{} {}", session.0, stream.read().expect("its events").len());
                }
            }
            ["holders", repository] => {
                let holders = onevcs::session_holders(repository).expect("the holders");
                println!("{}", serde_json::to_string(&holders).expect("json"));
            }
            ["holders-of", repositories @ ..] => {
                let holders: Vec<_> = onevcs::session_holders_of(repositories)
                    .into_iter()
                    .map(|held| held.expect("the holders"))
                    .collect();
                println!("{}", serde_json::to_string(&holders).expect("json"));
            }
            _ => panic!("no such question: {question:?}"),
        }
    }
}
