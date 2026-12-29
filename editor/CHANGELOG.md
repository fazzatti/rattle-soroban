# Changelog

## 0.2.0

- Added Rattle 0.4.0 proof review commands for expanding and explaining rules and checking a saved baseline. An edit retires the old result.
- Added completions, navigation, hints and suggested edits for reusable proofs, required cases, precise failures, keyed renewals and named client replies.
- Expanded the bundled SDK 30.1.0 reference to 584 method signatures, including generated token specifications and value constructors.
- Added hover help for imports, patterns, macros and library methods with ambiguous receivers. Attribute completion now includes contract traits, argument builders and crate names.

## 0.1.0

- Added syntax highlighting, contract snippets and live compiler diagnostics for `.rt` files.
- Added light and dark `.rt` icons with a check mark forming the leg of the R. The extension adds a Stellar badge.
- Added IntelliSense for Soroban methods and verification clauses, including inline parameters and return types.
- Added Rust SDK declarations, descriptions and source links on hover. Signature help includes type bounds and documented failure conditions.
- Added help for Rust primitives, patterns, macros, attributes, storage entries and generated clients.
- Added Go to Definition for bundled SDK source and local declarations, file-local references and a contract outline.
- Added plain-language hints for every rule when the cursor is on a function or group signature. Move to one rule to focus on it, or adjust `rattle.conditionHints` to show all hints or hide them.
- Added reusable `conditions` groups with `apply`, argument help, references and navigation.
- Added independent folding for verification conditions, groups and method bodies.
- Added manual verification of a saved contract or one public function and its local calls, with a result for each condition.
- Added theme-aware colors for verified conditions, failures and counterexamples in the Rattle Verification output.
