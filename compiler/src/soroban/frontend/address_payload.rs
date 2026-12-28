//! SDK address payloads retain the full serialized ScVal locally. Only
//! the explicit conversion to Address or a matched BytesN<32> may leave
//! the method. Identity bytes never imply an authorization check.
use super::*;
use calls::host_expr;
use slices::{compare, num};

fn discriminator(bytes: Expr) -> Expr {
    // The SDK's serialized ScAddress has a four-byte ScVal tag followed
    // by a big-endian address tag. A public key has a further union tag.
    host_expr("bytes_get", vec![bytes, num(7)], Ty::U32)
}

pub(super) fn address(payload: Expr) -> Expr {
    let raw = host_expr(
        "deserialize_from_bytes",
        vec![payload.array_view(Ty::Bytes)],
        Ty::Val,
    );
    Expr::call(Op::Convert, vec![raw], Ty::Address)
}

fn kind(name: &str) -> Option<u32> {
    match name {
        "AddressPayload::AccountIdPublicKeyEd25519" => Some(0),
        "AddressPayload::ContractIdHash" => Some(1),
        _ => None,
    }
}

pub(super) fn variant(name: &str, value: &Expr) -> Res<(Expr, Expr)> {
    let tag = kind(name).ok_or("expected an AddressPayload variant")?;
    let bytes = value.clone().array_view(Ty::Bytes);
    let test = compare("==", discriminator(bytes.clone()), num(tag));
    let from = if tag == 0 { 12 } else { 8 };
    let payload = host_expr(
        "bytes_slice",
        vec![bytes, num(from), num(from + 32)],
        Ty::BytesN(32),
    );
    Ok((test, payload))
}

impl Scope<'_> {
    pub(super) fn address_payload(&mut self, addr: Expr) -> Expr {
        let mut code = vec![];
        let bytes = host_expr("serialize_to_bytes", vec![addr], Ty::Bytes);
        let bytes = self.save(bytes, &mut code);
        let tag = self.save(discriminator(bytes.clone()), &mut code);
        let scheme = host_expr("bytes_get", vec![bytes.clone(), num(11)], Ty::U32);
        let known = expr::select(
            compare("==", tag.clone(), num(0)),
            compare("==", scheme, num(0)),
            compare("==", tag, num(1)),
        );
        pattern::append(
            code,
            slices::checked(known, bytes.array_view(Ty::AddressPayload)),
        )
    }

    pub(super) fn payload_call(&mut self, id: &str, args: &[&E]) -> Res<Option<Expr>> {
        Ok(Some(match id {
            "Address::from_payload" => {
                count(id, args.len(), 2)?;
                self.require_env(Some(args[0]))?;
                address(self.expr(args[1], Some(&Ty::AddressPayload))?)
            }
            "AddressPayload::from_address" => {
                count(id, args.len(), 1)?;
                let value = self.expr(args[0], Some(&Ty::Address))?;
                self.address_payload(value)
            }
            _ => {
                let Some(tag) = kind(id) else {
                    return Ok(None);
                };
                count(id, args.len(), 1)?;
                let value = self.expr(args[0], Some(&Ty::BytesN(32)))?;
                let mut header = vec![0, 0, 0, 18, 0, 0, 0, tag as u8];
                if tag == 0 {
                    header.extend([0; 4]);
                }
                let bytes = Expr::call(Op::Data(header), vec![], Ty::Bytes);
                host_expr("bytes_append", vec![bytes, value], Ty::Bytes)
                    .array_view(Ty::AddressPayload)
            }
        }))
    }
}
