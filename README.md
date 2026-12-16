<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="96" alt="Virtual USB Manager icon" />
</p>

# Virtual USB Manager

A desktop app that moves USB passthrough devices between Proxmox VE VMs by drag and drop. It uses the Proxmox API only, with no SSH. Free and open source (MIT).

<img alt="Virtual USB Manager interface" src="docs/screenshot.png" />

## Features

- **Host, Mapping, Port** — the USB devices of each node, the cluster resource mappings and the physical ports, with the VM that uses each one
- **Nodes and datacenter** — one page per node, or all nodes on one page; running VMs as tiles
- **Drag and drop** — drag a device onto a VM to move it there, or below the VMs to remove it
- **Groups** — save a set of devices and move it in one drag; a VM with the whole group shows only the group, an incomplete group shows in red
- **Checks first** — one device on one VM, device connected, free slot, same node for host and port devices; a group moves all or nothing, and a failed write is undone
- **Hidden** — drag a VM or device to Hidden in the sidebar to hide it
- **Sign-in** — API token or password, with TOTP, recovery and Yubico 2FA; self-signed certificates pinned by fingerprint; secrets in the system keychain

## Install

Download the package for your system from [Releases](../../releases): `.deb`, `.rpm` or `.AppImage` for Linux, `.msi` or `.exe` for Windows, `.dmg` for macOS (Intel and Apple Silicon).

The app is not code-signed. On macOS, run this once after you move it to Applications:

```sh
xattr -dr com.apple.quarantine "/Applications/Virtual USB Manager.app"
```

On Windows, if SmartScreen stops the installer, click **More info**, then **Run anyway**.

## Sign-in

Proxmox lets only `root@pam`, signed in with a password, attach or remove host and port devices (`check_usb_perm` in qemu-server). An API token of `root@pam` does not count. A token can move resource mappings. To make one with only the permissions the app needs:

```sh
pveum role add USBManager --privs "VM.Audit VM.Config.HWType Mapping.Audit Mapping.Use"
pveum user add usb-manager@pve
pveum acl modify / --users usb-manager@pve --roles USBManager
pveum user token add usb-manager@pve app --privsep 0
```

Add `Sys.Modify` on `/` to also list host devices and ports. Resource mappings need Proxmox VE 8.0 or later. Containers (LXC) are not shown.

## Build

```sh
npm ci
npm run app:dev     # the app, with live reload (needs the Tauri prerequisites)
npm run dev:mock    # the UI in a browser with a fake cluster
npm test            # Rust tests
npm run app:build   # installers in target/release/bundle
```

GitHub Actions builds Linux, Windows and macOS when the workflow is started by hand on `main`. With `release` set, it also publishes the release.

Proxmox is a registered trademark of Proxmox Server Solutions GmbH. This project is not affiliated with Proxmox.
