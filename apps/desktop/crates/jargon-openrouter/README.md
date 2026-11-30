# jargon-openrouter

OpenRouter rewrite route on top of the shared provider service in `jargon-direct-api`.

- **Key.** `pkce.rs` provisions an OpenRouter API key through OpenRouter's browser authorization
  (`https://openrouter.ai/auth`, PKCE with `S256`, a loopback callback on a random path). The code and key stay
  in native memory and are stored in the macOS Keychain under `com.jargon.desktop.providers.openrouter`.
  Removing the key locally does not revoke it on OpenRouter.
- **Model and routing.** One model, `openai/gpt-6-luna`, routed to the `openai` provider only:
  `only: ["openai"]`, `order: ["openai"]`, `allow_fallbacks: false`, `require_parameters: true`,
  `data_collection: "deny"`. That routing setting is not a zero-retention guarantee; OpenRouter's and the
  provider's own policies still apply.
- **Route checks.** `check_route` and `check_image_route` read OpenRouter's public model metadata, with no key
  and no inference. `prepare` checks it, and `dispatch` checks it again before sending. The response must name
  the expected model and provider or it is rejected.
- **Images.** `prepare_image` attaches one native screenshot when the route's public metadata lists image
  input for the model.

Use `OpenRouterService`, not `Service::<OpenAi>::for_openrouter` directly: the latter skips the metadata check.

Tests use loopback fixtures. The `public_route_check` example reads only public metadata. From `apps/desktop`:

```sh
cargo test --locked -p jargon-openrouter
cargo run --locked -p jargon-openrouter --example public_route_check
```
