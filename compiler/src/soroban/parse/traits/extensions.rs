//! Signatures for private implementations of SDK traits. The same parser
//! checks user declarations and built-ins. Keep the latter separate so an
//! unrelated local trait with the same name preserves its own contract.
use super::*;
use syn::parse::Parser;

fn declarations() -> BTreeMap<String, Definition> {
    let read = |input: ParseStream| {
        let layout = modules::Layout::index(input)?;
        let mut scope = layout.scope(vec![]);
        let mut traits = Traits::default();
        while !input.is_empty() {
            traits.declaration(input, &mut scope)?;
        }
        scope.check()?;
        Ok(traits.definitions)
    };
    read.parse_str(include_str!("../../stdlib/extensions.rt"))
        .expect("invalid built-in SDK value trait")
}

#[derive(Default)]
pub(super) struct Index {
    values: BTreeMap<String, Definition>,
    markers: BTreeSet<String>,
}

impl Index {
    pub(super) fn resolve(
        items: &mut [Item],
        records: &BTreeSet<String>,
        declared: &BTreeMap<String, Definition>,
    ) -> Self {
        let mut index = Self::default();
        for item in items {
            let Item::Impl(owner, Some(header)) = item else {
                continue;
            };
            let Some(id) = &header.trait_name else {
                continue;
            };
            if !records.contains(owner) || declared.contains_key(id) {
                continue;
            }
            if index.values.is_empty() {
                index.values = declarations();
                index.values.retain(|id, _| !declared.contains_key(id));
            }
            header.extension = index.values.contains_key(id);
            if id == "SpecShakingMarker" {
                index.markers.insert(owner.clone());
            }
        }
        index
    }

    pub(super) fn for_owner(
        &self,
        name: &Ident,
        owner: &Ident,
        supplied: &[Body],
    ) -> Option<Definition> {
        let mut def = self.values.get(&name.to_string())?.clone();
        if name == "Event"
            && !self.markers.contains(&owner.to_string())
            && !supplied.iter().any(|m| m.sig.ident == "publish")
        {
            // The default publish has a method-level marker bound. Do
            // not materialize its body for a topics/data-only receiver.
            def.methods.retain(|(sig, _)| sig.ident != "publish");
        }
        Some(def)
    }
}
