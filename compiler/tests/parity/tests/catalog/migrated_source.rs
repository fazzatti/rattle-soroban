//! Migration discards Rust lint levels and preserves SDK declarations.
//! The direct comparison keeps the original attributes. Walk parsed
//! attributes only so that token streams passed to macros stay intact.
use std::ops::Range;
use syn::visit::Visit;

#[derive(Default)]
struct Levels(Vec<Range<usize>>);

impl<'a> Visit<'a> for Levels {
    fn visit_attribute(&mut self, attr: &'a syn::Attribute) {
        if let syn::Meta::List(meta) = &attr.meta {
            if matches!(meta.delimiter, syn::MacroDelimiter::Paren(_))
                && ["allow", "expect", "warn", "deny", "forbid"]
                    .iter()
                    .any(|level| meta.path.is_ident(*level))
            {
                self.0.push(
                    attr.pound_token.span.byte_range().start
                        ..attr.bracket_token.span.close().byte_range().end,
                );
            }
        }
    }
}

pub(super) fn without_lints(mut source: String) -> String {
    let mut levels = Levels::default();
    levels.visit_file(&syn::parse_file(&source).unwrap());
    levels.0.sort_unstable_by_key(|at| at.start);
    for at in levels.0.into_iter().rev() {
        source.replace_range(at, "");
    }
    source
}

#[test]
fn only_parsed_lint_levels_leave_the_migration_reference() {
    let original = r#"#![warn(unused)]
#[contract]
#[deny(warnings)]
struct Board;
#[allow(dead_code)]
#[contractimpl]
impl Board {
    #[forbid(unsafe_code)]
    pub fn legacy(a:u32)->u32{
        let note="é #[allow(unused)]";
        #[expect(deprecated, reason="SDK compatibility")]
        let value=legacy_call(a);
        value
    }
}
#[my::expect(deprecated)]
#[allow="custom"]
#[cfg_attr(any(),allow(dead_code))]
fn other(){ opaque!(#[deny(warnings)] a); }"#;
    let expected = original
        .replace("#![warn(unused)]", "")
        .replace("#[deny(warnings)]\nstruct", "\nstruct")
        .replace("#[allow(dead_code)]", "")
        .replace("#[forbid(unsafe_code)]", "")
        .replace(r#"#[expect(deprecated, reason="SDK compatibility")]"#, "");
    assert_eq!(without_lints(original.to_owned()), expected);
}
