# JAIne UI rules

Browser dialogs are forbidden throughout JAIne, including the tray webview.
Never use `alert()`, `confirm()` or `prompt()`, directly or through a wrapper.
Show feedback and validation next to the relevant control or in the existing
feedback area. When consent is required, use explicit actions in the page.
Keep existing authorization checks. Do not introduce blocking popups.

Run `node --test agent-rs/web/*.test.cjs` from the repository root after UI changes.
