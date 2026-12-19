//! The ways a caller of `gh api` writes a header, and what only reads like one.
//!
//! `src/usage/recording.rs` takes any argument that names the header for one. The gate holds it
//! to these lists, and `tests/smoke/recording.rs` holds the lists, and the reading, to the `gh`
//! installed there: one copy, so neither can say something of `gh` the other does not.

/// What the header's value holds, of a scheme `gh` sends no token of its own under.
pub const GIVEN: &str = "ghp_stand-in-of-the-caller";

/// `gh` sends the `Authorization` header given instead of the token it holds.
pub const GIVES_THE_HEADER: [&[&str]; 9] = [
    &["-H", "Authorization: bearer ghp_stand-in-of-the-caller"],
    &[
        "--header",
        "Authorization: bearer ghp_stand-in-of-the-caller",
    ],
    &[
        "-H",
        "Accept: */*",
        "-iH",
        "authorization: bearer ghp_stand-in-of-the-caller",
    ],
    &["-HAuthorization: bearer ghp_stand-in-of-the-caller"],
    &["-H=Authorization: bearer ghp_stand-in-of-the-caller"],
    &["-iHAuthorization: bearer ghp_stand-in-of-the-caller"],
    &["-iH=Authorization: bearer ghp_stand-in-of-the-caller"],
    &["--header=Authorization: bearer ghp_stand-in-of-the-caller"],
    &["--header=authorization:bearer ghp_stand-in-of-the-caller"],
];

/// `gh` sends the token it holds: nothing here names the header, though each holds its name.
pub const NAMES_NO_HEADER: [&[&str]; 3] = [
    &["-f", "note=authorization:example"],
    &["-H", "X-Note: authorization: example"],
    &["-f", "note=see the -H authorization: option"],
];

/// `gh` sends its own token here too, and the record names none: it cannot be told from a
/// header without knowing every option `gh` has.
pub const ONLY_READS_LIKE_ONE: [&[&str]; 1] = [&["-f", "authorization:note=example"]];
