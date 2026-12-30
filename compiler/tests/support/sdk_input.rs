//! Construct the unannotated SDK input for syntax and migration tests.
#[path = "../host/annotations.rs"]
mod annotations;

pub fn plain(source: &str) -> String {
    let body = annotations::strip(source.to_owned());
    format!("#![no_std]\n{}", body.trim_start())
}
