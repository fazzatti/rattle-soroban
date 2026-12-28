// Unit tests for the RPC reader. These invented values never enter a report.
import { Contract, StrKey, xdr } from "npm:@stellar/stellar-sdk@17.5.0";
import { decode } from "./decode.ts";
import { controlled } from "./control.ts";
import { select } from "./select.ts";

Deno.test("measure only original exports and require every selected argument", () => {
  const header =
    "guest,method,parameters,wrong_types,wrong_arities\napp,read,0,3,2\n";
  const rows = "app\tread\tkey\napp\tupgraded\tother\n";
  const selected = select(rows, header);
  check(
    selected.text === "app\tread\tkey\n" &&
      selected.excluded.join() === "app.upgraded",
  );
  for (
    const bad of [
      rows + rows,
      rows.replace("read", "omit"),
      rows.replace("key", "key\t00"),
    ]
  ) {
    let failed = false;
    try {
      select(bad, header);
    } catch {
      failed = true;
    }
    check(failed);
  }
});
function check(condition: unknown) {
  if (!condition) throw Error("failed assertion");
}
function sample(tag: number) {
  const hash = new Uint8Array(32).fill(tag);
  const own = StrKey.encodeContract(new Uint8Array(32).fill(tag + 13));
  const code = tag.toString(16).padStart(2, "0").repeat(32);
  const instance = new Contract(own);
  const footprint = new xdr.LedgerFootprint({
    readOnly: [
      instance.getFootprint(),
      xdr.LedgerKey.contractCode(new xdr.LedgerKeyContractCode({ hash })),
    ],
    readWrite: [],
  });
  const resources = new xdr.SorobanResources({
    footprint,
    instructions: 70,
    diskReadBytes: 0,
    writeBytes: 0,
  });
  const data = new xdr.SorobanTransactionData({
    resources,
    resourceFee: 12n,
    ext: xdr.SorobanTransactionDataExt.v0(),
  });
  const reply = {
    latestLedger: 14,
    transactionData: data.toXdr("base64"),
    minResourceFee: "12",
    results: [{ xdr: instance.address().toScVal().toXdr("base64"), auth: [] }],
  };
  return {
    own,
    code,
    reply,
    read: (partial: Record<string, unknown> = {}) =>
      decode({ ...reply, ...partial }, own, code),
  };
}
Deno.test("an extended reply needs an equivalent stock control and bounded counters", () => {
  const { reply, own, code } = sample(3);
  const meters = { cpuInstructions: "21", memoryBytes: "30" };
  const extra = { ...reply, preflightMetrics: meters };
  const ok = controlled(extra, reply, own, code, 40);
  check(ok?.metrics.cpuInsns === 21 && ok.metrics.memoryBytes === 30);
  check(
    controlled(extra, { ...reply, minResourceFee: "14" }, own, code, 40) ===
      null,
  );
  check(
    controlled(
      extra,
      { ...reply, results: sample(4).reply.results },
      own,
      code,
      40,
    ) === null,
  );
  for (
    const [a, b] of [
      [reply, reply],
      [extra, extra],
      [extra, null],
      [extra, { ...reply, latestLedger: 15 }],
      [{ ...extra, preflightMetrics: { ...meters, memoryBytes: "41" } }, reply],
      [
        { ...extra, preflightMetrics: { ...meters, cpuInstructions: "71" } },
        reply,
      ],
      [
        { ...extra, preflightMetrics: { ...meters, cpuInstructions: "-1" } },
        reply,
      ],
      [{ ...extra, preflightMetrics: { ...meters, memoryBytes: 3.5 } }, reply],
      [{ ...extra, cost: { memBytes: "30" } }, reply],
    ]
  ) {
    let failed = false;
    try {
      controlled(a, b, own, code, 40);
    } catch {
      failed = true;
    }
    check(failed);
  }
});
Deno.test("recording nonces must bind the same unsigned address, write and creation", () => {
  const { reply, own, code } = sample(3);
  const address = new Contract(own).address().toScAddress();
  const data = xdr.SorobanTransactionData.fromXdr(
    reply.transactionData,
    "base64",
  );
  function record(nonce: bigint, keyNonce = nonce, fee = data.resourceFee) {
    const credentials = xdr.SorobanCredentials.sorobanCredentialsAddress(
      new xdr.SorobanAddressCredentials({
        address,
        nonce,
        signatureExpirationLedger: 0,
        signature: xdr.ScVal.scvVoid(),
      }),
    );
    const rootInvocation = new xdr.SorobanAuthorizedInvocation({
      function: xdr.SorobanAuthorizedFunction
        .sorobanAuthorizedFunctionTypeContractFn(
          new xdr.InvokeContractArgs({
            contractAddress: address,
            functionName: "check",
            args: [],
          }),
        ),
      subInvocations: [],
    });
    const auth = new xdr.SorobanAuthorizationEntry({
      credentials,
      rootInvocation,
    });
    const k = {
      contract: address,
      key: xdr.ScVal.scvLedgerKeyNonce(new xdr.ScNonceKey({ nonce: keyNonce })),
      durability: xdr.ContractDataDurability.temporary,
    };
    const key = xdr.LedgerKey.contractData(new xdr.LedgerKeyContractData(k));
    const after = new xdr.LedgerEntry({
      lastModifiedLedgerSeq: 0,
      data: xdr.LedgerEntryData.contractData(
        new xdr.ContractDataEntry({
          ...k,
          ext: xdr.ExtensionPoint.v0(),
          val: xdr.ScVal.scvVoid(),
        }),
      ),
      ext: xdr.LedgerEntryExt.v0(),
    });
    const footprint = new xdr.LedgerFootprint({
      readOnly: data.resources.footprint.readOnly,
      readWrite: [key],
    });
    const resources = new xdr.SorobanResources({
      ...data.resources,
      footprint,
    });
    return {
      ...reply,
      transactionData: new xdr.SorobanTransactionData({
        ext: data.ext,
        resources,
        resourceFee: fee,
      }).toXdr("base64"),
      results: [{ ...reply.results[0], auth: [auth.toXdr("base64")] }],
      stateChanges: [{
        type: "created",
        before: null,
        key: key.toXdr("base64"),
        after: after.toXdr("base64"),
      }],
    };
  }
  const meters = { cpuInstructions: "21", memoryBytes: "30" };
  const a = { ...record(200n), preflightMetrics: meters }, b = record(300n);
  const original = JSON.stringify(a);
  check(controlled(a, b, own, code, 40)?.metrics.memoryBytes === 30);
  check(JSON.stringify(a) === original);
  for (
    const changed of [
      record(300n, 200n),
      record(300n, 300n, 13n),
      { ...b, stateChanges: [] },
      { ...b, extra: "unexpected" },
    ]
  ) check(controlled(a, changed, own, code, 40) === null);
});
Deno.test("guest identity is normalized only in typed fields", () => {
  const a = sample(1), b = sample(2);
  check(a.read().outcome === b.read().outcome);
  check(
    a.read().metrics.instructions === 70 && a.read().metrics.readOnly === 2,
  );
  const bytes = (v: number) => ({
    results: [{
      xdr: xdr.ScVal.scvBytes(new Uint8Array(32).fill(v)).toXdr("base64"),
      auth: [],
    }],
  });
  check(a.read(bytes(1)).outcome !== b.read(bytes(2)).outcome);
  for (
    const wrong of [
      () => decode(a.reply, a.own, b.code),
      () => decode(a.reply, b.own, a.code),
      () => a.read({ error: "failure" }),
      () => a.read({ restorePreamble: {} }),
      () => a.read({ minResourceFee: "0.0" }),
    ]
  ) {
    let failed = false;
    try {
      wrong();
    } catch {
      failed = true;
    }
    check(failed);
  }
});
Deno.test("omit absent memory and recognize only matching server resource fields", () => {
  const a = sample(3);
  const entry = (key: string, contractId: xdr.ContractId | null = null) =>
    new xdr.DiagnosticEvent({
      inSuccessfulContractCall: true,
      event: new xdr.ContractEvent({
        ext: xdr.ExtensionPoint.v0(),
        type: xdr.ContractEventType.diagnostic,
        contractId,
        body: xdr.ContractEventBody.v0(
          new xdr.ContractEventV0({
            topics: [
              xdr.ScVal.scvSymbol("core_metrics"),
              xdr.ScVal.scvSymbol(key),
            ],
            data: xdr.ScVal.scvU64(19n),
          }),
        ),
      }),
    }).toXdr("base64");
  check(!("memoryBytes" in a.read().metrics));
  check(a.read({ cost: { memBytes: "0" } }).metrics.memoryBytes === 0);
  check(
    !("memoryBytes" in
      a.read({
        events: [entry("mem_byte", new xdr.ContractId(new Uint8Array(32)))],
      }).metrics),
  );
  const result = a.read({ events: [entry("mem_byte"), entry("cpu_insn")] });
  check(result.metrics.memoryBytes === 19 && result.metrics.cpuInsns === 19);
  check(result.outcome === a.read().outcome);
  try {
    a.read({ cost: { memBytes: "12" }, events: [entry("mem_byte")] });
  } catch {
    return;
  }
  throw Error("inconsistent memory claims");
});
