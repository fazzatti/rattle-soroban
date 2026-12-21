//! Names accepted by compiler/src/soroban/parse/contract.rs::sdk_import.
//! An import is a path, so it must never insert a macro body or call.
use crate::source::Source;

pub const MODULES: &[(&str,&str)] = &[
    ("soroban_sdk", "The supported Stellar smart contract SDK. Rattle resolves these names without linking a Rust crate."),
    ("token", "Token and Stellar Asset clients and argument builders."),
    ("auth", "Authorization contexts and the custom account interface."),
    ("crypto", "SDK digest and group value types."),
    ("bls12_381", "Typed SDK values for the BLS12-381 host service."),
    ("bn254", "Typed SDK values for the BN254 host service."),
    ("unwrap", "The SDK trait for extracting an expected value or trapping."),
    ("env", "Rattle shorthand for accessing the current contract and its environment."),
    ("ledger", "Read the current ledger sequence, time or network information."),
    ("deployer", "Rattle calls for creating and upgrading contracts."),
    ("prng", "Rattle calls to the environment’s pseudorandom number generator."),
    ("host", "Low-level contract host functions from the compiler’s pinned Soroban environment."),
    ("custom_account", "Helpers for authorization checks in a custom account."),
    ("storage", "Storage operations for numeric Rattle contracts."),
    ("events", "Event operations for numeric Rattle contracts."),
    ("xdr", "Encode and decode Soroban values using XDR."),
];

pub fn names(module: &str) -> &'static [&'static str] {
    match module {
        "" => &["soroban_sdk"],
        "soroban_sdk" => &[
            "Env",
            "Address",
            "MuxedAddress",
            "Symbol",
            "String",
            "Val",
            "Error",
            "Bytes",
            "BytesN",
            "Vec",
            "Map",
            "U256",
            "I256",
            "Timepoint",
            "Duration",
            "ContractExecutable",
            "ContractExecutableRef",
            "InvokeError",
            "contract",
            "contractimpl",
            "contracttype",
            "contractclient",
            "contractevent",
            "contracterror",
            "contractmeta",
            "symbol_short",
            "assert_with_error",
            "panic_with_error",
            "log",
            "map",
            "vec",
            "bytes",
            "bytesn",
            "IntoVal",
            "TryFromVal",
            "token",
            "auth",
            "crypto",
            "unwrap",
        ],
        "token" => &[
            "TokenClient",
            "StellarAssetClient",
            "TokenArgs",
            "StellarAssetArgs",
        ],
        "auth" => &[
            "Context",
            "CustomAccountInterface",
            "InvokerContractAuthEntry",
            "SubContractInvocation",
            "ContractContext",
            "ContractExecutable",
            "ContractExecutableRef",
            "CreateContractHostFnContext",
            "CreateContractWithConstructorHostFnContext",
        ],
        "crypto" => &["Hash", "bls12_381", "bn254"],
        "bls12_381" => &[
            "Bls12381G1Affine",
            "Bls12381G2Affine",
            "Bls12381Fr",
            "Bls12381Fp",
            "Bls12381Fp2",
        ],
        "bn254" => &["Bn254G1Affine", "Bn254G2Affine", "Bn254Fp", "Bn254Fr"],
        "unwrap" => &["UnwrapOptimized"],
        _ => &[],
    }
}

pub fn module(src: &Source, i: usize) -> Option<&str> {
    // The dialect only accepts file-level imports. A partially typed import
    // can end in the middle of a nested group.
    let mut at = i;
    let mut prefix = None;
    while at > 0 {
        at -= 1;
        match src.word(at) {
            "use" => return Some(prefix.unwrap_or("")),
            "," => {
                at = src.parent(at)?;
                if src.word(at) != "{" {
                    return None;
                }
            }
            "{" => {}
            ":" if at >= 2 && src.word(at - 1) == ":" => {
                prefix.get_or_insert(src.word(at - 2));
                at -= 2;
            }
            _ => return None,
        }
    }
    None
}
