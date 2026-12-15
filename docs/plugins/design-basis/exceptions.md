# Exceptions

## live-config-can-stop-unannounced

**Live config can stop without telling the application**

- **Departs from** — [work that stops or slows](risk-budget.md#work-that-stops-or-slows), which allows a missing safeguard only if the application can detect the trouble in code. The risk is described in [live config stays off](mitigations/live-config-stays-off.md).
- **Scope** — `ganzir-config-live-tokio` only. It covers a config file that can't be watched, a reload thread that can't start, a running watch that fails, and a panic during a reload that ends the thread. In each case the application isn't told in its own code that later edits may not apply.
- **Authorizing maintainer** — Nathaniel May, 2026-12-15.
- **Exit issue** — [ganzir-plugins#8](https://github.com/nathaniel-may/ganzir-plugins/issues/8). The exception ends when a typed Message tells the application.
