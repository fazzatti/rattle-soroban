//! Lower alloc::format! to owned UTF-8. SDK Debug depends on the Wasm
//! guest representation. In particular, address text is redacted while
//! some numeric objects expose a relative handle.
use super::*;
use expr::select;
use sdk::Handle;
use types::ConversionKind;

mod arguments;
mod collections;
mod records;
pub(super) use records::capture_arguments;

pub(super) fn recognizes(path: &syn::Path) -> bool {
    let ids = &path.segments;
    path.is_ident("format")
        || (ids.len() == 2 && ids[0].ident == "alloc" && ids[1].ident == "format")
}

fn text(s: &str) -> Expr {
    text::literal(s).array_view(Ty::OwnedText)
}

fn joined(parts: Vec<Expr>) -> Expr {
    parts
        .into_iter()
        .reduce(owned_text::join)
        .unwrap_or_else(|| text(""))
}

fn wrapped(prefix: &str, content: Expr) -> Expr {
    joined(vec![text(prefix), content, text(")")])
}

fn render(how: Render, value: Expr) -> Expr {
    // Deduplicate helpers by the actual argument representation.
    let input = match how {
        Render::Val if value.ty != Ty::Val => value.array_view(Ty::Val),
        Render::Bytes { .. } if value.ty != Ty::Bytes => value.array_view(Ty::Bytes),
        _ => value,
    };
    Expr::call(Op::Render(how), vec![input], Ty::OwnedText)
}

fn decimal(value: Expr) -> Expr {
    render(
        Render::Decimal {
            signed: value.ty == Ty::I32,
        },
        value,
    )
}

impl Scope<'_> {
    fn debug_value(&mut self, value: Expr) -> Res<Expr> {
        use Ty::*;
        // Decode each argument only once, even when formatting picks a
        // constant label or inspects several fields of the same argument.
        let mut code = vec![];
        let item = self.save(value, &mut code);
        let body = match &item.ty {
            Bool => select(item, text("true"), text("false")),
            U32 | I32 => decimal(item),
            U64 | I64 | U128 | I128 => render(Render::Wide(item.ty.clone()), item),
            Val | Error | Timepoint | Duration | U256 | I256 => render(Render::Val, item),
            String => text("String(..)"),
            Symbol => text("Symbol(..)"),
            Address => text("Address(..)"),
            MuxedAddress => {
                let tag = Expr::call(Op::Wire(Wire::Tag), vec![item], U32);
                let muxed = Expr::literal(U32, soroban_env_common::Tag::MuxedAddressObject as u32);
                select(
                    self.arithmetic("==", tag, muxed)?,
                    text("MuxedAddress(..)"),
                    text("Address(..)"),
                )
            }
            Bytes => wrapped("Bytes(", render(Render::Bytes { array: false }, item)),
            BytesN(n) => wrapped(
                &format!("BytesN<{n}>("),
                render(Render::Bytes { array: false }, item),
            ),
            Curve(kind) => {
                let name = format!("{kind:?}(");
                let wire = kind.wire();
                let how = if wire == U256 {
                    Render::Val
                } else {
                    Render::Bytes { array: true }
                };
                wrapped(&name, render(how, item.array_view(wire)))
            }
            ConversionError(ConversionKind::Sdk) => text("ConversionError"),
            InvokeError => {
                let contract = Expr::call(Op::IsContractError, vec![item.clone()], Bool);
                let n = Expr::call(Op::ErrorCode, vec![item], U32);
                select(contract, wrapped("Contract(", decimal(n)), text("Abort"))
            }
            AddressPayload => {
                let (test, account) =
                    address_payload::variant("AddressPayload::AccountIdPublicKeyEd25519", &item)?;
                let (_, contract) =
                    address_payload::variant("AddressPayload::ContractIdHash", &item)?;
                select(
                    test,
                    wrapped("AccountIdPublicKeyEd25519(", self.debug_value(account)?),
                    wrapped("ContractIdHash(", self.debug_value(contract)?),
                )
            }
            Vec(t) if **t == Val => render(Render::ValList, item),
            Vec(_) | Map(..) => self.debug_collection(item)?,
            Named(name) if self.defs.origins.sdk_type(name) => self.debug_record(name, &item)?,
            _ => return Err(format!("unsupported guest Debug value {:?}", item.ty)),
        };
        Ok(pattern::append(code, body))
    }
}
