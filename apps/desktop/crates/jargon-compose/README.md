# jargon-compose

Pure prompt compilation and result validation for rewriting. No model, HTTP, capture, insertion or credential code is linked; provider crates send what this crate compiles.

## Entry points

- `compile(request, current_identity, current_policy, wire_budget)` returns `Bypass` (Dictate, Literal or an exact code phrase) or an immutable `Compiled`. The host freezes mappings, profile and context before calling. `WireBudget` must count the selected adapter's full wire framing and schema; unknown limits reject rather than truncate.
- `Compiled::payload()`, `policy()`, `result_schema()` and `portable_result_schema()` expose what is sent. `proposal_schema(schema)` is the proposal-only form that local routes send.
- `validate(compiled, response_json, current_identity, current_policy, capability_validator)` checks the closed result, perspective, provenance, markers, additions and budgets. Capability arguments are checked by the registry's validator; `NoCapabilities` refuses every argument proposal. Material-change heuristics set review flags; they do not certify meaning.

The policy text is `policy-v5.txt` (`POLICY_VERSION`, transform-v5), with perspective roles in `roles.rs` (`PERSPECTIVE_POLICY_VERSION`). User data cannot extend either. Requests and compiled objects contain user text, so never log or serialize them into diagnostics.

## Testing

`cargo test --locked -p jargon-compose` from `apps/desktop`. `src/tests/golden_cases.rs` pins compiled prompts, payloads, schemas and validation results with digests; a change to any of them must be deliberate and update those digests.
