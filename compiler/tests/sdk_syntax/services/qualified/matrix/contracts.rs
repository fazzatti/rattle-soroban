use super::Probe;

pub(super) fn invocation(owner: &str, name: &str) -> Probe {
    match owner {
        "CustomAccount" => match name {
            "delegate_auth" => Probe::args("signer:Address", "&signer"),
            "get_delegated_signers" => Probe::default(),
            _ => panic!("missing {owner}::{name}"),
        },
        "Deployer" => match name {
            "with_current_contract" => {
                Probe::args("salt:BytesN<32>", "salt").then(".deployed_address()")
            }
            "with_address" => {
                Probe::args("who:Address,salt:BytesN<32>", "who,salt").then(".deployed_address()")
            }
            "with_stellar_asset" => Probe::args("asset:Bytes", "asset").then(".deployed_address()"),
            "upload_contract_wasm" => Probe::args("code:Bytes", "code"),
            "update_current_contract_wasm" => Probe::args("code:BytesN<32>", "code"),
            "update_current_contract" => {
                Probe::args("code:BytesN<32>", "ContractExecutable::Wasm(code)")
            }
            name if name.starts_with("extend_ttl") && name.ends_with("_with_limits") => {
                Probe::args("target:Address", "target,100,10,90")
            }
            name if name.starts_with("extend_ttl") => {
                Probe::args("target:Address", "target,20,100")
            }
            _ => panic!("missing {owner}::{name}"),
        },
        "DeployerWithAddress" => match name {
            "deployed_address" => Probe::args("salt:BytesN<32>", ""),
            "deploy" => Probe::args("salt:BytesN<32>,code:BytesN<32>", "code"),
            "deploy_v2" => Probe::args("salt:BytesN<32>,code:BytesN<32>,n:u32", "code,(n,)"),
            "deploy_contract" => Probe::args(
                "salt:BytesN<32>,code:BytesN<32>,n:u32",
                "ContractExecutable::Wasm(code),(n,)",
            ),
            _ => panic!("missing {owner}::{name}"),
        },
        "DeployerWithAsset" => Probe::args("asset:Bytes", ""),
        "StellarAssetClient" | "TokenClient" => {
            // Keep the real MuxedAddress transfer overload and distinguish
            // contract failure from successful reply conversion.
            let method = name.strip_prefix("try_").unwrap_or(name);
            let call = match method {
                "allowance" => Probe::args(
                    "token:Address,from:Address,spender:Address",
                    "&from,&spender",
                ),
                "approve" => Probe::args(
                    "token:Address,from:Address,spender:Address,amount:i128,until:u32",
                    "&from,&spender,&amount,&until",
                ),
                "balance" | "trust" | "authorized" | "set_admin" => {
                    Probe::args("token:Address,who:Address", "&who")
                }
                "transfer" => Probe::args(
                    "token:Address,from:Address,to:MuxedAddress,amount:i128",
                    "&from,&to,&amount",
                ),
                "transfer_from" => Probe::args(
                    "token:Address,spender:Address,from:Address,to:Address,amount:i128",
                    "&spender,&from,&to,&amount",
                ),
                "burn" | "mint" | "clawback" => {
                    Probe::args("token:Address,who:Address,amount:i128", "&who,&amount")
                }
                "burn_from" => Probe::args(
                    "token:Address,spender:Address,who:Address,amount:i128",
                    "&spender,&who,&amount",
                ),
                "set_authorized" => {
                    Probe::args("token:Address,who:Address,allow:bool", "&who,&allow")
                }
                "admin" | "name" | "symbol" | "decimals" => Probe::args("token:Address", ""),
                _ => panic!("missing {owner}::{name}"),
            };
            if method == name {
                call
            } else {
                call.then(".unwrap().is_ok()")
            }
        }
        _ => panic!("missing {owner}::{name}"),
    }
}
