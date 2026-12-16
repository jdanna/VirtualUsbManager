# CLAUDE.md

Guidance for work in this repo.

## What this is

Virtual USB Manager: a free (MIT) Tauri 2 desktop app. It connects to a Proxmox VE node or cluster through the API (no SSH), lists USB devices, mappings and ports, and moves `usbN` VM config entries between QEMU VMs by drag and drop. Saved groups move many devices in one step.

## Layout

- `crates/pve-usb/`: all Proxmox logic, with no Tauri dependency. `client.rs` (HTTP, token/ticket auth, 2FA, ticket renewal), `tls.rs` (CA roots or a pinned SHA-256 fingerprint), `spec.rs` (parse and write `usbN` values), `inventory.rs` (read the cluster), `ops.rs` (move, detach, group), `store.rs` (config.json), `secrets.rs` (system keychain).
- `src-tauri/`: thin command layer (`src/lib.rs`). All API traffic stays in Rust: the webview never sees a ticket or secret.
- `src/`: React 18 + TypeScript + Vite 7. `api.ts` mirrors the Rust types: change both sides together. `drag.tsx` is the HTML5 drag and drop layer. `board.ts` repeats the Rust checks of `ops.rs` (plan, check, check_slots, group all-or-nothing) for the UI: change both together. The mock backend runs the same `board.ts` checks. `board/Sidebar.tsx` lists hosts, node pills and Groups. `board/TopBar.tsx` is the tab bar (spring-loaded during a drag) with draggable pills; `board/rows.ts` builds the pills. A node page (`Workspace.tsx`, `NodeBoard`) shows the node's VMs as columns (`board/VmCard.tsx`); `board/GroupEditor.tsx` edits groups. Both pages use `.split` in `styles.css`: the top bar is as tall as its pills need, at most 50%, and each half scrolls. `hidden.ts` keeps hidden VMs and devices per server, and `pages/HiddenPage.tsx` lists them; `stored.ts` saves the last page and tabs. `assigned.ts` records which VM each group was last moved to (`board.ts` `groupOnVmState` uses it to show incomplete groups). Both use localStorage. The board shows running VMs only unless "Show stopped VMs" is set (localStorage).
- `src/dev/mock.ts`: fake backend for `npm run dev:mock`. Release builds do not contain it.
- `assets/icon.svg`: icon master. `npm run icons` makes `src-tauri/icons/` and copies it to `src/assets/`.

## Commands

```sh
npm test               # cargo test -p pve-usb (unit, fake Proxmox, local TLS server)
npm run build          # tsc + vite build
npm run dev:mock       # UI in a browser with the fake backend
npm run app:dev        # the real app (needs WebKitGTK dev libs on Linux)
cargo clippy --workspace --all-targets -- -D warnings
```

CI (`.github/workflows/build.yml`) runs only when it is started by hand on `main`. A push or a tag starts nothing: run the checks above before a push. To build: `gh workflow run build.yml --ref main`. To release: change the version, push `main`, then run the same command with `-f release=true`. It tags the version and publishes the release after every job passes, with generated notes to edit after. Use `main` only: a run on another branch or a tag cannot leave its cache for the next one. MaxineStudio and BVE9100 work the same way.

## Proxmox facts (verified in source, do not change without checking again)

- qemu-server `check_usb_perm`: only `$authuser eq 'root@pam'` may set or delete a raw `host=` value (device ID or port). An API token authenticates as `root@pam!name`, which fails this check. `mapping=` needs `VM.Config.HWType` on the VM and `Mapping.Use` on `/mapping/usb/<id>`. `host=spice` needs `VM.Config.HWType` only.
- `GET /nodes/{node}/hardware/usb` needs `Sys.Modify` on `/`.
- `GET /cluster/mapping/usb` lists only mappings with `Mapping.Audit`, `Mapping.Use` or `Mapping.Modify`.
- 14 slots (`usb0` to `usb13`). `inventory::usb_slot_limit` gives 5 for other VMs. Slots from `usb5` and USB hotplug need machine version >= 7.1 and ostype l26 or Windows > 7.
- Proxmox puts error text in the HTTP reason phrase. `client.rs` reads it from `hyper::ext::ReasonPhrase`.

## Gotchas

- Tauri commands must return `Send` futures. A stream of closures over borrowed items gives a higher-ranked lifetime error that appears only in the Tauri crate. `inventory::run_parallel` boxes owned futures to avoid it. `tests/client.rs` (`futures_are_send`) catches a regression without building Tauri.
- Drop targets read the dragged item from a ref (`drag.tsx`), not from React state. dragenter and dragover can arrive before React renders the new state.
- `dragDropEnabled: false` in `tauri.conf.json` is required: Tauri's file-drop handling blocks HTML5 drag and drop on Windows.
- The `ring` crypto provider is deprecated in rustls (no post-quantum key exchange). It is kept on purpose: see the comment in `tls.rs`.

## Writing style

Write prose, comments, commit messages and docs in Simplified Technical English: short sentences, active voice, one idea per sentence. Keep code identifiers and standard technical terms intact.
