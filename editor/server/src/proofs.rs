//! Help for the compiler's proof-only vocabulary. A hint never carries
//! solver status. Checked reply types and expansions come from the front end.
use crate::{navigation::markdown, Document};

pub const LIBRARY: &[(&str, &str, &str, &str)] = &[
    (
        "fungible", "can_move", "balances, from, to, amount",
        "Fee-free transfer domain including sufficient funds, self-transfers and destination overflow.",
    ),
    (
        "fungible", "move_exact", "balances, from, to, amount",
        "Debit and credit exactly once in net value. Restrict balance writes to these accounts.",
    ),
    (
        "fungible", "issue", "balances, to, amount, supply",
        "Increase an account and optionally its supply by the same amount.",
    ),
    (
        "fungible", "burn", "balances, from, amount, supply",
        "Reduce an account and optionally its supply by the same amount.",
    ),
    (
        "grant", "approve", "grant, amount, until",
        "Replace the grant. Verify amount and ledger limits.",
    ),
    (
        "grant", "transfer_errors", "grant, balances, from, to, amount, error",
        "Prove the first error of a Base delegated transfer.",
    ),
    (
        "grant", "burn_errors", "grant, balances, from, amount, error",
        "Prove the first error of a Base delegated burn.",
    ),
    (
        "grant", "spend", "grant, amount",
        "Spend a valid grant and preserve its deadline. Zero cannot write the grant.",
    ),
    (
        "grant", "remaining", "grant",
        "Read zero if unavailable. The deadline ledger is usable.",
    ),
    (
        "grant", "available", "grant, amount",
        "Check whether this grant can fund a delegated spend.",
    ),
    (
        "grant", "paired", "amount, deadline",
        "Require the two persistent grant fields to be present together or absent together.",
    ),
    (
        "grant", "split", "amount[key], deadline[key]",
        "Require both fields for a live split grant.",
    ),
    (
        "grant", "split_or_zero", "amount[key], deadline[key]",
        "Model the SDK fallback of zero for a missing deadline.",
    ),
    (
        "vault", "scale", "virtual_shares, decimals_offset",
        "Prove the exact power of ten for decimal offsets from 0 through 10.",
    ),
    (
        "vault", "deposit_floor", "result, assets, supply, virtual_shares, reply",
        "Round minted shares down at this quote.",
    ),
    (
        "vault", "mint_ceil", "result, shares, supply, virtual_shares, reply",
        "Round required assets up at this quote.",
    ),
    (
        "vault", "withdraw_ceil", "result, assets, supply, virtual_shares, reply",
        "Round required shares up at this quote.",
    ),
    (
        "vault", "redeem_floor", "result, shares, supply, virtual_shares, reply",
        "Round received assets down at this quote.",
    ),
    (
        "nft", "owner", "owners, id, address",
        "Check both ownership presence and identity.",
    ),
    (
        "nft", "clear_approval", "delegates, expiry, id",
        "Remove both the delegate and deadline.",
    ),
    (
        "nft", "enumerated", "owner, count, index, tokens, global_index, global_tokens, supply, next",
        "Establish and preserve inverse indexes, supply and monotone allocation.",
    ),
    (
        "policy", "eligible", "deadline, allowed",
        "Require a permitted country and a future Unix deadline.",
    ),
    (
        "policy", "unlocked", "balances, locked, owner",
        "Check that the remaining balance covers locked units.",
    ),
    (
        "policy", "daily_cap", "sent, owner, cap",
        "Bound this account's usage in the current UTC day.",
    ),
];

impl Document {
    pub fn labels(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let s = &self.src;
        self.function_at(i)
            .into_iter()
            .flat_map(|f| &f.rules)
            .filter(|r| s.word(r.start) == "calls")
            .flat_map(|r| r.clone())
            .filter(|&j| s.tokens[j].name() && s.word(j + 1) == ":" && s.word(j + 2) != ":")
    }

    pub fn reply(&self, i: usize) -> Option<usize> {
        let s = &self.src;
        let reference = i >= 2 && s.word(i - 2) == "response" && s.word(i - 1) == "(";
        if !reference && s.word(i + 1) != ":" {
            return None;
        }
        let mut matches = self.labels(i).filter(|&j| s.word(j) == s.word(i));
        let decl = matches.next()?;
        (matches.next().is_none() && (decl == i || reference && decl < i)).then_some(decl)
    }

    pub fn reply_type(&self, i: usize) -> Option<&str> {
        let f = self.function_at(i)?;
        self.analysis
            .named_responses
            .get(self.src.word(f.keyword + 1))?
            .get(self.src.word(i))
            .map(String::as_str)
    }

    // Only explicit refactor actions. Never infer authorization or a
    // trusted summary from a method's name. The versioned edit is a
    // candidate the user can inspect, then check with Verify.
    pub fn proof_actions(&self, uri: &str, at: usize) -> serde_json::Value {
        use serde_json::json;
        let s = &self.src;
        let mut actions = vec![];
        let Some((f, body)) = self.functions.iter().find_map(|f| {
            let b = f.body?;
            (s.start(f.keyword) <= at
                && at < s.end(f.end - 1)
                && self.analysis.exports.contains(s.word(f.keyword + 1)))
            .then_some((f, b))
        }) else {
            return json!([]);
        };
        let has = |kind: &str| f.rules.iter().any(|r| s.word(r.start) == kind);
        let mut edit = |title: &str, start: usize, end: usize, text: String| {
            actions.push(json!({"title":title,"kind":"refactor.rewrite",
                "edit":{"documentChanges":[{"textDocument":{"uri":uri,"version":self.version},
                "edits":[{"range":s.range(start..end),"newText":text}]}]}}));
        };
        let at = s.end(body - 1);
        if !has("reads") && !has("apply") {
            edit(
                "Review open reads · try forbidding storage reads",
                at,
                at,
                "\n        reads {}".into(),
            );
        }
        if !has("cover")
            && (f.args..body).any(|j| {
                s.word(j) == "amount"
                    && s.word(j + 1) == ":"
                    && matches!(s.word(j + 2), "i128" | "u128" | "u32" | "u64")
            })
        {
            edit(
                "Require a successful zero-amount case",
                at,
                at,
                "\n        cover { amount == 0 }".into(),
            );
        }
        let text = s.text[s.start(f.args)..s.start(body)]
            .split_whitespace()
            .collect::<String>();
        if text.contains("->Option<Address>")
            && text.contains("result.is_some()")
            && !text.contains("result.unwrap()")
        {
            for r in &f.rules {
                for i in r.clone() {
                    let name = s.word(i);
                    if s.word(i + 1) == "."
                        && s.word(i + 2) == "has"
                        && s.word(i + 3) == "("
                        && s.word(i + 5) == ")"
                        && self
                            .analysis
                            .storage
                            .get(name)
                            .is_some_and(|table| table.value == "Address")
                    {
                        let key = s.word(i + 4);
                        let check =
                            format!("result.is_none() || result.unwrap() == old({name}[{key}])");
                        edit(
                            &format!("Also check the returned address against {name}"),
                            at,
                            at,
                            format!("\n        ensures {{ {check} }}"),
                        );
                    }
                }
            }
        }
        for r in &f.rules {
            let start = r.start;
            let single =
                !(start + 2..r.end - 1).any(|i| s.word(i) == "," && s.parent(i) == Some(start + 1));
            if s.word(start) == "modifies"
                && !has("renews")
                && single
                && r.clone()
                    .any(|i| matches!(s.word(i), "extend_ttl" | "extend_ttl_with_limits"))
            {
                edit(
                    "Require this renewal on successful paths",
                    s.start(start),
                    s.end(start),
                    "renews".into(),
                );
            }
            if s.word(start) == "calls"
                && single
                && s.word(start + 2) != "if"
                && s.word(start + 2) != "for"
                && s.word(start + 2) != "}"
                && self.labels(start).next().is_none()
            {
                edit(
                    "Name this external reply for response(quote)",
                    s.start(start + 2),
                    s.start(start + 2),
                    "quote: ".into(),
                );
            }
        }
        serde_json::Value::Array(actions)
    }

    pub fn proof_help(&self, i: usize) -> Option<String> {
        let s = &self.src;
        let name = s.word(i);
        if s.word(i + 1) == ":" && s.word(i + 2) != ":" && self.rule_at(i) == Some("cover") {
            return Some(markdown(
                &format!("cover {{ {name}: … }}"),
                "Require a defined observation on one feasible success or the specified first \
                 contract error. Names are local to the method and cannot change its assumptions.",
            ));
        }
        if self.reply(i).is_some() {
            let ty = self.reply_type(i).unwrap_or("external reply");
            return Some(markdown(
                &format!("response({name}) -> {ty}"),
                "Bound to this call declaration. Its guard must hold at every use. \
                 The local proof leaves the callee's behavior open.",
            ));
        }
        if i >= 3 && s.word(i - 1) == ":" && s.word(i - 2) == ":" {
            if let Some((_, _, args, help)) = LIBRARY
                .iter()
                .find(|(family, id, _, _)| *family == s.word(i - 3) && *id == name)
            {
                return Some(markdown(
                    &format!("{}::{name}({args})", s.word(i - 3)),
                    help,
                ));
            }
        }
        if (s.word(i + 1) == ":" || i > 0 && matches!(s.word(i - 1), "{" | "," | ":"))
            && LIBRARY.iter().any(|e| e.0 == name)
        {
            return Some(markdown(
                &format!("rattle::proof::{name}"),
                "Built-in proof library. Use apply for groups and predicates inside expressions.",
            ));
        }
        // Aggregate operators are reserved only in module invariants.
        // In particular, Map.keys() must keep its ordinary SDK hover.
        let invariant = s
            .parent(i)
            .is_some_and(|open| open > 0 && s.word(open - 1) == "invariant");
        let hint = match name {
            "invariant" if s.word(i + 1) == "{" => {
                "Check the constructor and preservation by every writer. Run whole-contract verification for full coverage."
            }
            "rattle" | "proof" if s.word(i + 1) == ":" => {
                "Proof-only imports. No executable contract dependency."
            }
            "sum" if invariant && s.word(i + 1) == "(" => {
                "Mathematical sum of a balance table. The proof examines value changes at each distinct key."
            }
            "burned" if invariant => {
                "Cumulative units destroyed according to committed burn events."
            }
            "keys" if invariant && s.word(i + 1) == "(" => {
                "All typed keys, including absent entries with a numeric default of zero."
            }
            _ => return None,
        };
        Some(markdown(name, hint))
    }
}
