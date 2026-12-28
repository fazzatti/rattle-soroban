//! Soroban SDK getters expose the original entry, before Stellar CLI
//! reduces Rust module paths. Keep raw names separate from public ABI
//! names and never guess a module or dependency's crate name.
use super::*;
use stellar_xdr::ScSpecEntry as Entry;
use stellar_xdr::ScSpecTypeDef as Type;

#[derive(Default)]
pub(in crate::soroban) struct Origins {
    pub root: Option<String>,
    pub paths: BTreeMap<String, Vec<String>>,
    pub dependencies: BTreeMap<String, String>,
    external: BTreeMap<String, String>,
}

impl Origins {
    pub(in crate::soroban) fn sdk(&mut self, names: impl Iterator<Item = String>) {
        for name in names {
            let prefix = match name.as_str() {
                "Executable" => "::soroban_sdk::address",
                "ContractExecutable" | "ContractExecutableRef" => "::soroban_sdk",
                _ => "::soroban_sdk::auth",
            };
            self.external
                .insert(name.clone(), format!("{prefix}::{name}"));
        }
    }

    pub(in crate::soroban) fn sdk_type(&self, name: &str) -> bool {
        self.external.contains_key(name)
    }

    pub(in crate::soroban) fn token(&mut self, names: impl Iterator<Item = String>) {
        for name in names {
            let module = if name == "TokenMetadata" {
                "metadata"
            } else {
                "events"
            };
            self.external.insert(
                name.clone(),
                format!("::soroban_token_sdk::{module}::{name}"),
            );
        }
    }

    fn qualify(&self, target: &mut StringM<SC_SPEC_TYPE_NAME_LIMIT>) -> Res<()> {
        let key = std::str::from_utf8(target.as_slice()).map_err(|e| e.to_string())?;
        let path = if let Some(name) = self.external.get(key) {
            name.clone()
        } else {
            let input = self
                .paths
                .get(key)
                .ok_or_else(|| format!("no SDK declaration for {key}"))?;
            let (root, modules) = match input.as_slice() {
                [first, rest @ ..] if self.dependencies.contains_key(first) => {
                    (&self.dependencies[first], rest)
                }
                _ => {
                    let root = self.root.as_ref().ok_or_else(|| {
                        format!(
                            "spec_xdr for {key} needs the Rust crate name. \
                             Add #![crate_name = \"my_contract\"] or migrate its Cargo.toml"
                        )
                    })?;
                    (root, input.as_slice())
                }
            };
            let mut path = format!("::{root}");
            for name in modules {
                path.push_str("::");
                path.push_str(name);
            }
            format!("{path}::{key}")
        };
        *target = path.as_str().try_into().map_err(|_| {
            format!(
                "qualified SDK type name exceeds the {SC_SPEC_TYPE_NAME_LIMIT}-byte limit for {key}"
            )
        })?;
        Ok(())
    }

    fn qualify_type(&self, ty: &mut Type) -> Res<()> {
        match ty {
            Type::Udt(t) => self.qualify(&mut t.name)?,
            Type::Option(t) => self.qualify_type(&mut t.value_type)?,
            Type::Vec(t) => self.qualify_type(&mut t.element_type)?,
            Type::Map(t) => {
                self.qualify_type(&mut t.key_type)?;
                self.qualify_type(&mut t.value_type)?;
            }
            Type::Result(t) => {
                self.qualify_type(&mut t.ok_type)?;
                self.qualify_type(&mut t.error_type)?;
            }
            Type::Tuple(t) => {
                for field in t.value_types.iter_mut() {
                    self.qualify_type(field)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn raw_bytes(&self, mut value: Entry, limits: Limits) -> Res<Vec<u8>> {
        match &mut value {
            Entry::FunctionV0(f) => {
                for arg in f.inputs.iter_mut() {
                    self.qualify_type(&mut arg.type_)?;
                }
                for result in f.outputs.iter_mut() {
                    self.qualify_type(result)?;
                }
            }
            Entry::UdtStructV0(s) => {
                self.qualify(&mut s.name)?;
                for f in s.fields.iter_mut() {
                    self.qualify_type(&mut f.type_)?;
                }
            }
            Entry::UdtEnumV0(e) => self.qualify(&mut e.name)?,
            Entry::UdtErrorEnumV0(e) => self.qualify(&mut e.name)?,
            Entry::UdtUnionV0(e) => {
                self.qualify(&mut e.name)?;
                for case in e.cases.iter_mut() {
                    if let ScSpecUdtUnionCaseV0::TupleV0(variant) = case {
                        for field in variant.type_.iter_mut() {
                            self.qualify_type(field)?;
                        }
                    }
                }
            }
            Entry::EventV0(e) => {
                self.qualify(&mut e.name)?;
                for field in e.params.iter_mut() {
                    self.qualify_type(&mut field.type_)?;
                }
            }
        }
        value.to_xdr(limits).map_err(|e| e.to_string())
    }
}

impl Defs {
    pub(in crate::soroban) fn generated_spec(
        &self,
        owner: &str,
        method: &str,
    ) -> Res<Option<Vec<u8>>> {
        let value = if method == "spec_xdr" {
            let resolved;
            let owner = if let Some(alias) = self.names.aliases.get(owner) {
                let Ty::Named(ty) = self.names.parse(alias)? else {
                    return Ok(None);
                };
                resolved = ty;
                resolved.as_str()
            } else {
                owner
            };
            if let Some(data) = self
                .types
                .get(owner)
                .filter(|_| !self.names.local_records.contains(owner))
            {
                entry(owner, data, self)
            } else if let Some(info) = self.events.get(owner) {
                event(owner, info, self)
            } else {
                return Ok(None);
            }
        } else if let Some(name) = method.strip_prefix("spec_xdr_") {
            let key = format!("{owner}::{name}");
            if let Some(sig) = self.spec_functions.get(&key) {
                function_doc(name, sig, self, &key)
            } else {
                let Some(sig) = self.functions.get(name).filter(|s| {
                    s.public
                        && self.contracts.contains(owner)
                        && self.associated.get(name).is_some_and(|n| n == owner)
                }) else {
                    return Ok(None);
                };
                function(name, sig, self)
            }
        } else {
            return Ok(None);
        };
        self.origins.raw_bytes(value, Limits::none()).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_xdr_encoding_preserves_the_writer_error_and_never_returns_partial_bytes() {
        let origins = Origins::default();
        let entry = Entry::FunctionV0(ScSpecFunctionV0 {
            name: "quote".try_into().unwrap(),
            ..Default::default()
        });
        let expected = entry.to_xdr(Limits::none()).unwrap();
        let too_short = Limits::len(expected.len() - 1);
        let error = origins.raw_bytes(entry.clone(), too_short).unwrap_err();
        assert_eq!(error, "length limit exceeded");
        let exact = origins
            .raw_bytes(entry, Limits::len(expected.len()))
            .unwrap();
        assert_eq!(exact, expected);
    }

    #[test]
    fn raw_names_require_utf8_and_a_known_declaration() {
        let origins = Origins::default();
        let mut invalid = StringM::try_from([0xffu8]).unwrap();
        assert!(origins.qualify(&mut invalid).is_err());
        assert_eq!(invalid.as_slice(), &[0xff]);
        let mut missing = StringM::try_from("Undeclared").unwrap();
        let error = origins.qualify(&mut missing).unwrap_err();
        assert!(error.contains("no SDK declaration for Undeclared"));
        assert_eq!(missing.as_slice(), b"Undeclared");
    }

    #[test]
    fn dependency_names_are_resolved_by_the_first_module_only() {
        let mut origins = Origins {
            root: Some("root".into()),
            ..Default::default()
        };
        let id = "__rattle_dep0";
        origins.dependencies.insert(id.into(), "library".into());
        origins
            .paths
            .insert("Bid".into(), vec![id.into(), "auction".into()]);
        origins
            .paths
            .insert("Lot".into(), vec!["sales".into(), id.into()]);
        for (name, path) in [
            ("Bid", "::library::auction::Bid"),
            ("Lot", "::root::sales::__rattle_dep0::Lot"),
        ] {
            let mut wire = StringM::try_from(name).unwrap();
            origins.qualify(&mut wire).unwrap();
            assert_eq!(wire.as_slice(), path.as_bytes());
        }
    }
}
