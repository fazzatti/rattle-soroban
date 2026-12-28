#![no_std]
extern crate alloc;

use alloc::string::String;
use soroban_sdk::{contract, contractimpl, Bytes, Env};

#[contract]
pub struct Editions;

#[contractimpl]
impl Editions {
    /// Lowercase a four-byte label, respecting final sigma in its word.
    pub fn lower(e: Env, word: u32) -> Bytes {
        let data = word.to_be_bytes();
        let text = str::from_utf8(&data).unwrap_or("");
        let label = text.to_lowercase();
        Bytes::from_slice(&e, label.as_bytes())
    }

    /// Allow expansions such as a sharp s into a pair of capital letters.
    pub fn upper(e: Env, word: u32) -> Bytes {
        let data = word.to_be_bytes();
        let text = str::from_utf8(&data).unwrap_or("");
        let label = text.to_uppercase();
        Bytes::from_slice(&e, label.as_bytes())
    }

    /// Fold the ASCII edition code while preserving its non-ASCII prefix.
    pub fn code(e: Env, loud: bool) -> Bytes {
        let source = "πId";
        let label = if loud {
            source.to_ascii_uppercase()
        } else {
            source.to_ascii_lowercase()
        };
        Bytes::from_slice(&e, label.as_bytes())
    }

    /// Choose a separator for a two-part reference.
    pub fn separator(e: Env, wide: bool) -> Bytes {
        let label = "a-b".replace('-', if wide { "—" } else { "/" });
        Bytes::from_slice(&e, label.as_bytes())
    }

    /// Change at most the requested number of path separators.
    pub fn prefix(e: Env, n: u32) -> Bytes {
        let label = "a/b/".replacen('/', ":", n as usize);
        Bytes::from_slice(&e, label.as_bytes())
    }

    /// Render a marker with an explicitly limited width.
    pub fn rule(e: Env, n: u32) -> Bytes {
        let label = "·".repeat((n % 8) as usize);
        Bytes::from_slice(&e, label.as_bytes())
    }

    /// Thaw an immutable label, append its edition and freeze the encoded bytes.
    pub fn archive(e: Env, revised: bool) -> Bytes {
        let title = String::from("π").into_boxed_str();
        let mut owned = title.into_string();
        owned.push(if revised { '2' } else { '1' });
        let sealed = owned.into_boxed_str().into_boxed_bytes();
        Bytes::from_slice(&e, &sealed)
    }
}
