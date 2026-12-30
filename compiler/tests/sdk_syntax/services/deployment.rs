//! A Deployer parameter is an SDK trait obligation. The raw host ABI
//! accepts byte objects with no witness of their Rust type or extent.
use crate::{contract, error};
use rattle_soroban::compile_unverified;

fn fixture(stmt: &str) -> String {
    format!(
        r#"
        use soroban_sdk::deploy::{{Deployer,DeployerWithAddress,DeployerWithAsset}};
        use soroban_sdk::crypto::bn254::Bn254Fp;
        struct Salt(BytesN<32>);
        impl IntoVal<Env,BytesN<32>> for Salt {{
            fn into_val(&self,_:&Env)->BytesN<32> {{self.0.clone()}}
        }}
        struct Blob(Bytes);
        impl FromVal<Env,Blob> for Bytes {{
            fn from_val(_:&Env, data:&Blob)->Bytes {{data.0.clone()}}
        }}
        struct Maybe(BytesN<32>);
        impl TryIntoVal<Env,BytesN<32>> for Maybe {{
            type Error=ConversionError;
            fn try_into_val(&self,_:&Env)->Result<BytesN<32>,Self::Error>{{Ok(self.0.clone())}}
        }}
        #[contractimpl] impl Test {{
            pub fn action(e:Env, a:Address, s:BytesN<32>, h:BytesN<32>, blob:Bytes, raw:Val, fp:Bn254Fp) {{
                let d=e.deployer();
                {stmt};
            }}
        }}"#
    )
}

fn compile(stmt: &str) -> Vec<u8> {
    compile_unverified(&contract(&fixture(stmt)))
        .unwrap_or_else(|e| panic!("{stmt}: {e}"))
        .wasm
}

#[test]
fn deployment_guest_exports_only_the_public_factory_methods() {
    let source = include_str!("../../host/tests/values/wire/deployment_inputs.rt");
    let bytes = compile_unverified(source).unwrap().wasm;
    let abi = rattle_soroban::inspect_sdk_wasm(&bytes).unwrap();
    let methods = [
        ("hashes", 1),
        ("ids", 1),
        ("gap", 1),
        ("raw", 1),
        ("assets", 1),
        ("publish", 1),
        ("install", 4),
        ("external", 4),
        ("reject", 3),
        ("legacy", 2),
        ("replace", 1),
    ];
    for (name, arity) in methods {
        assert_eq!(abi.functions[name], arity, "{name}");
    }
    assert_eq!(abi.functions.len(), methods.len());
    assert_eq!(abi.specification.len(), methods.len());
}

#[test]
fn executable_wasm_is_an_owned_fixed_field_in_both_constructor_paths() {
    let inline = "d.with_current_contract(s).deploy_contract(ContractExecutable::Wasm(VALUE),())";
    let bound = "let code=ContractExecutable::Wasm(VALUE); d.with_current_contract(s).deploy_contract(code,())";
    for constructor in [inline, bound] {
        for value in [
            "h",
            "e.crypto().sha256(&blob).to_bytes()",
            "e.crypto().keccak256(&blob).into()",
            "[0u8;32].into_val(&e)",
            "Salt(h).into_val(&e)",
        ] {
            compile(&constructor.replace("VALUE", value));
        }
        for value in [
            "e.crypto().sha256(&blob)",
            "&h",
            "[0u8;32]",
            "([0u8;32])",
            "Salt(h)",
            "BytesN::<31>::from_array(&e,&[0u8;31])",
            r#"b"01234567890123456789012345678901""#,
        ] {
            let source = fixture(&constructor.replace("VALUE", value));
            let reason = error(&source);
            assert!(
                reason.contains("BytesN"),
                "{constructor}, {value}: {reason}"
            );
        }
    }
    // The SDK still supplies IntoVal for each of these generic inputs.
    compile("d.with_current_contract([0;32]).deploy_v2(e.crypto().sha256(&blob),())");
    compile("d.with_current_contract(h).deploy(Salt(s))");
}

#[test]
fn deployment_byte_literals_keep_their_reference_and_width() {
    for stmt in [
        r#"d.upload_contract_wasm(*b"code")"#,
        r#"let a=b"code"; d.upload_contract_wasm(*a)"#,
        r#"let a=b"code"; d.upload_contract_wasm(&a[..])"#,
        r#"let name="code"; d.upload_contract_wasm(name)"#,
        r#"let name:&str="code"; d.upload_contract_wasm(name)"#,
        "d.with_current_contract([255;32]).deployed_address()",
    ] {
        compile(stmt);
    }
    for (stmt, expected) in [
        (r#"let a=b"code"; d.upload_contract_wasm(a)"#, "by value"),
        (
            r#"let a=b"code"; let alias=a; d.upload_contract_wasm(alias)"#,
            "by value",
        ),
        (r#"d.upload_contract_wasm(&"code")"#, "by value"),
        (
            r#"let borrowed=&"code"; d.upload_contract_wasm(borrowed)"#,
            "by value",
        ),
        (
            r#"let plain="code"; let borrowed=&plain; d.upload_contract_wasm(borrowed)"#,
            "by value",
        ),
        (
            "let a=[0u8;31]; d.with_current_contract(a).deployed_address()",
            "[u8; 31]",
        ),
        ("d.with_address(a,[0;33]).deployed_address()", "[u8; 33]"),
        (
            "d.update_current_contract_wasm([256;32])",
            "byte must be in 0..=255",
        ),
        (
            "d.with_current_contract(&Salt(s)).deployed_address()",
            "by value",
        ),
    ] {
        let reason = error(&fixture(stmt));
        assert!(reason.contains(expected), "{stmt}: {reason}");
    }
}

#[test]
fn method_and_qualified_deployment_calls_select_the_same_conversions() {
    for (method, qualified) in [
        (
            "d.with_current_contract(Salt(s)).deployed_address()",
            "DeployerWithAddress::deployed_address(&Deployer::with_current_contract(&d,Salt(s)))",
        ),
        (
            "d.with_address(a,fp).deployed_address()",
            "DeployerWithAddress::deployed_address(&Deployer::with_address(&d,a,fp))",
        ),
        (
            "d.with_stellar_asset(Blob(blob)).deployed_address()",
            "DeployerWithAsset::deployed_address(&Deployer::with_stellar_asset(&d,Blob(blob)))",
        ),
        (
            "d.upload_contract_wasm(Blob(blob))",
            "Deployer::upload_contract_wasm(&d,Blob(blob))",
        ),
        (
            "d.update_current_contract_wasm(raw)",
            "Deployer::update_current_contract_wasm(&d,raw)",
        ),
        (
            "d.with_current_contract(s).deploy(Salt(h))",
            "DeployerWithAddress::deploy(&d.with_current_contract(s),Salt(h))",
        ),
        (
            "d.with_current_contract(s).deploy_v2(Salt(h),(7u32,))",
            "DeployerWithAddress::deploy_v2::<(u32,)>(&d.with_current_contract(s),Salt(h),(7,))",
        ),
    ] {
        assert_eq!(compile(method), compile(qualified), "{method}");
    }
}

#[test]
fn sdk_byte_conversions_keep_literal_widths_and_slice_lengths() {
    for stmt in [
        "d.with_current_contract([0;32]).deployed_address()",
        "d.with_stellar_asset([0,0,0,0]).deployed_address()",
        "d.with_current_contract(e.crypto().sha256(&blob)).deploy_v2(raw,())",
        "let args=(9u32,); d.with_current_contract(raw).deploy_v2(Salt(h),args)",
        "let args=Vec::<Val>::new(&e); d.with_current_contract(raw).deploy_v2(Salt(h),args)",
        r#"d.upload_contract_wasm("wasm")"#,
        r#"let data:&[u8]=b"code"; d.upload_contract_wasm(data)"#,
        "let buf=[0u8;5]; d.with_stellar_asset(&buf[1..]).deployed_address()",
        "d.upload_contract_wasm(raw)",
        "d.upload_contract_wasm(s)",
    ] {
        compile(stmt);
    }
}

#[test]
fn deployment_does_not_invent_byte_impls_or_infer_arbitrary_upload_widths() {
    for (stmt, why) in [
        (
            "d.with_current_contract(blob).deployed_address()",
            "with_current_contract expects IntoVal<Env, BytesN<32>>",
        ),
        ("d.with_address(a,[0;31]).deployed_address()", "[u8; 31]"),
        ("d.with_current_contract(&s).deployed_address()", "by value"),
        (
            "d.with_current_contract(Maybe(s)).deployed_address()",
            "IntoVal<Env, BytesN<32>>",
        ),
        (
            "d.with_stellar_asset(Salt(s)).deployed_address()",
            "IntoVal<Env, Bytes>",
        ),
        (
            "d.update_current_contract_wasm(blob)",
            "IntoVal<Env, BytesN<32>>",
        ),
        (
            "d.update_current_contract_wasm(BytesN::<31>::from_array(&e,&[0u8;31]))",
            "BytesN<31>",
        ),
        ("d.with_current_contract(s).deploy(&h)", "by value"),
        (
            "d.with_current_contract(s).deploy_v2(blob,())",
            "deploy_v2 expects IntoVal",
        ),
        (
            "d.with_current_contract(s).deploy_contract(ContractExecutable::Wasm(Salt(h)),())",
            "BytesN",
        ),
        (
            "let short:BytesN<31>=d.upload_contract_wasm(blob)",
            "BytesN",
        ),
        ("d.upload_contract_wasm(&blob)", "by value"),
        (r#"d.upload_contract_wasm(b"code")"#, "&[u8]"),
        (
            "d.upload_contract_wasm(1u32)",
            "upload_contract_wasm expects IntoVal",
        ),
        ("d.upload_contract_wasm()", "expects 1"),
    ] {
        let message = error(&fixture(stmt));
        assert!(message.contains(why), "{stmt}: {message}");
    }
}
