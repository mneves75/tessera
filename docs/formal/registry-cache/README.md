# Registry conditional HTTP cache

[RegistryCache.tla](RegistryCache.tla) models `fetch_registry_cached` and
`InstallWindow::send` in [install.rs](../../../crates/agent_panel/src/install.rs).

| Model action | Source and meaning |
| --- | --- |
| `BeginFetch` | Validates any loaded `RegistryCacheEntry` before attaching `If-None-Match` / `If-Modified-Since`; corrupt or empty caches send no validator. |
| `RedirectHop` | Models `InstallWindow::send` creating a fresh redirect request that carries `Accept-Encoding` only and drops conditional validators across hops. |
| `Receive200`, `Receive304` | Accepts `304 Not Modified` only when a validated conditional request was sent on a non-redirected entry and refuses unexpected `304` responses otherwise. |

The two negative controls accept `304 Not Modified` on an empty/corrupt cache
and forward conditional headers across a redirect hop.
