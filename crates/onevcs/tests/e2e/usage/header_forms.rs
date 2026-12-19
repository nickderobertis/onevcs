//! The ways a caller of `gh api` writes a header, and what only reads like one.
//!
//! `src/usage/recording.rs` reads these as `gh` does. The gate holds it to this list, and
//! `tests/smoke/recording.rs` holds the list, and the reading, to the `gh` installed there:
//! one list, so neither can say something of `gh` the other does not.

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

/// It does not: each names the header where no header is read, or `gh` refuses it unsent.
pub const GIVES_NO_HEADER: [&[&str]; 7] = [
    &["-f", "note=authorization:example"],
    &["-f", "authorization: example"],
    &["-fHauthorization: example"],
    &["-H", "X-Note: authorization: example"],
    &["--headers=authorization: example"],
    &["-H"],
    &["--", "-H", "authorization: example"],
];
