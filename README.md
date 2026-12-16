# Virtual USB Manager

Move USB passthrough devices between Proxmox VE virtual machines by drag and drop.

The app connects to a Proxmox VE node or cluster through the Proxmox API. It needs no SSH access. It shows the USB devices of each node, the USB resource mappings and the physical ports. Drag a device onto a VM to move it there. The app removes the device from the VM that has it, then adds it to the new VM.

Virtual USB Manager is free and open source (MIT). It runs on Linux, Windows and macOS.

![Virtual USB Manager](docs/screenshot.png)

## Features

- **One page per node.** The sidebar lists your saved hosts. The connected host shows one pill per cluster node. A node page has a top bar with four tabs: Host (devices by vendor and product ID), Mapping (cluster resource mappings), Port (physical ports) and Groups. Below it, the node's running VMs form a grid of tiles with small device and group pills. Pills show short names: hover for the full name and details. Select **Show stopped VMs** to see the others.
- **All nodes at once.** Click the connected host in the sidebar to see every node's devices and VMs on one page.
- **Groups on VMs.** A VM that has every device of a group shows only the group. If a group was moved to a VM but some devices are not there, the group gets a red border and a count such as 1/2, and the devices that are there show one by one.
- **Groups in the top bar.** The devices of a group sit next to each other in a yellow outline. Drag the outline's label to move the whole group, or drag one pill to move only that device.
- **Drag and drop.** Drag a device or a group from the top bar onto a VM to move it. To remove a device or group from its VM, drag it to the top bar or to the space below the VMs. The app shows where an item can go before you drop it. Hold a dragged item over a tab to open that tab.
- **Hidden.** Drag a VM tile or a device pill to **Hidden** in the sidebar to hide it. Open **Hidden** to see the list and unhide items. Hiding changes nothing on the server.
- **Remembers where you were.** At launch the app opens the last page and tab you had open.
- **Group editor.** Open **Groups** below the separator in the sidebar. Drag devices from the tabs at the top onto a group below. Use **Save group** on a VM to make a group from its devices.
- **Checks before each change.** A device is on one VM only: a move takes it off every other VM. The app refuses a move if the device is not connected, if the VM has no free slot, or if the device cannot reach the VM's node. A group moves only if every device in it can move. If a write fails part way, the app undoes the earlier steps.
- **Safe changes.** The app reads each VM config before it writes, and Proxmox refuses the write if the config changed in between.
- **Clusters.** Host and port devices stay on their own node. Resource mappings can move to a VM on any node that has an entry in the mapping.
- **Saved servers.** The app keeps your servers. It can keep the password or token secret in the system keychain.

## Install

Download the package for your system from [Releases](../../releases).

| System | Package |
| --- | --- |
| Linux | `.deb` (Debian, Ubuntu), `.rpm` (Fedora), or `.AppImage` |
| Windows | `.msi` or `-setup.exe` |
| macOS (Intel and Apple Silicon) | `.dmg` |

The app is not signed with a paid developer certificate:

- **macOS:** After you move the app to Applications, run this command once. Then open the app as usual.
  ```sh
  xattr -dr com.apple.quarantine "/Applications/Virtual USB Manager.app"
  ```
- **Windows:** SmartScreen can show "Windows protected your PC". Click **More info**, then **Run anyway**.

## Connect to Proxmox

Click **Add server** and enter the address of any node, for example `pve.lan` or `https://10.0.0.5:8006`.

### Choose a sign-in method

Proxmox lets only the `root@pam` user, signed in with a password, attach or remove host and port devices. This rule is in Proxmox itself (`check_usb_perm` in qemu-server). An API token of `root@pam` does not count as `root@pam`.

| What you want to move | Sign in with |
| --- | --- |
| Host devices, ports and mappings | `root@pam` and its password |
| Resource mappings only | An API token or any user with the permissions below |

The app supports two-factor login with TOTP codes, recovery keys and Yubico OTP. It does not support WebAuthn or U2F. For an account with only those methods, use an API token.

### Create an API token for mappings

Run these commands on a Proxmox node. They make a user with only the permissions the app needs.

```sh
pveum role add USBManager --privs "VM.Audit VM.Config.HWType Mapping.Audit Mapping.Use"
pveum user add usb-manager@pve
pveum acl modify / --users usb-manager@pve --roles USBManager
pveum user token add usb-manager@pve app --privsep 0
```

In the app, set **User** to `usb-manager@pve`, **Token ID** to `app`, and **Token secret** to the value that the last command prints.

To also see the Host and Port tabs with a token, give the user `Sys.Modify` on `/`. Proxmox requires it to list the USB devices of a node. The token still cannot move host or port devices.

To make a mapping, go to **Datacenter > Resource Mappings** in the Proxmox web UI. A mapping can point at a device on more than one node. The app can then move it between VMs on those nodes.

### Certificates

A new Proxmox install uses a self-signed certificate. The first time you connect, the app shows the certificate's SHA-256 fingerprint. Compare it with the fingerprint in the Proxmox web UI (**Node > System > Certificates**), then click **Trust and connect**. The app then accepts only that certificate for this server. If the certificate changes later, the app stops and warns you.

A server with a certificate from a public authority, such as Let's Encrypt, connects with no prompt.

## Moving devices

- **Running VMs:** Proxmox hot-plugs USB devices into a running VM when the VM's **Hotplug** option includes USB (the default). The VM must also use machine version 7.1 or later and a Linux or Windows 8+ guest type. Otherwise the change waits for the next VM restart. The app marks those entries "Applies on restart" or "Removed on restart".
- **Host or Port:** A Host entry follows the device to any port of the same node. A Port entry passes whatever is plugged into that port. If two devices have the same ID, use the Port tab to pick one.
- **Free slots:** The app puts a new device in the lowest free `usbN` slot. A VM has 14 slots. Slots above `usb4` need machine version 7.1 or later and a Linux or Windows 8+ guest type, so other VMs have 5. Each VM shows how many slots it uses.
- **Not connected:** A device that is not plugged in is dimmed and cannot be dragged. A group can hold it, but the group moves only when the device is back. If the app cannot read a node's USB list (no `Sys.Modify`), it cannot tell what is connected and lets Proxmox decide.

## Limitations

- The app manages QEMU virtual machines. It does not show containers (LXC).
- Resource mappings need Proxmox VE 8.0 or later.

## Where the app keeps data

- Servers, groups and settings: `config.json` in the app config folder (for example `~/.config/tools.retrograde.virtualusbmanager` on Linux).
- Passwords and token secrets: the system keychain (macOS Keychain, Windows Credential Manager, or GNOME Keyring or KWallet on Linux). Clear **Remember** to keep nothing.

## Build from source

You need Node.js 20 or later, Rust (stable) and the [Tauri system dependencies](https://v2.tauri.app/start/prerequisites/) for your platform.

```sh
npm ci
npm run app:dev       # run the app with live reload
npm run app:build     # make the installers in target/release/bundle
npm test              # Rust tests: parsing, moves, TLS and login against local fakes
npm run dev:mock      # the UI in a browser at localhost:1420, with a fake cluster
```

`npm run icons` makes the app icons from `assets/icon.svg`.

GitHub Actions builds every platform on each push (`.github/workflows/build.yml`). A pushed `v*` tag makes a draft release with the packages.

## License

MIT. See [LICENSE](LICENSE).

Proxmox is a registered trademark of Proxmox Server Solutions GmbH. This project is not affiliated with Proxmox.
