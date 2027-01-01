# iclip

**Copy on your iPhone, paste on Linux. And the other way around.**

iclip brings Apple's shared clipboard to the Linux desktop. You copy, you paste, and there is
nothing to do in between: no app on the iPhone, no shortcut to tap, no account, no server.
Everything stays in your own network.

[Install](#install) · [Macs](#macos) · [Security](#security) · [Problems](#if-it-does-not-work)

| | |
| --- | --- |
| **Text and pictures** | Both ways, up to 32 MB. iPhone photos arrive as PNG, so they paste anywhere |
| **Automatic** | Always running, and connects again by itself. Pair once with a PIN |
| **Passwords stay put** | Copies that a password manager marks as private are never shared |
| **Built to be safe** | No program on your desktop can read the key to your iPhone. [How](#security) |

## Platforms

| | |
| --- | --- |
| **iPhone** | iOS 27, with Developer Mode on |
| **Linux** | NixOS on x86 or ARM, with Wayland and a TPM 2.0 (or [`keyProtection`](#without-a-tpm)). [Other distributions](#other-distributions) need work by hand |
| **macOS** | Has this built in for the iPhone. iclip does not run on it: [see below](#macos) |

The desktop needs the Wayland protocol `ext-data-control` or `wlr-data-control`. niri, Sway, Hyprland
and KDE Plasma have one of them; GNOME 51 does not.

## Install

**1. Add iclip to `flake.nix`:**

```nix
{
  inputs.iclip = {
    url = "github:abdulrahman1s/iclip";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { nixpkgs, iclip, ... }: {
    nixosConfigurations.my-pc = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux"; # or "aarch64-linux"
      modules = [ iclip.nixosModules.default ./configuration.nix ];
    };
  };
}
```

**2. Turn it on:**

```nix
services.iclip = {
  enable = true;
  user = "alice";       # whose clipboard
  interface = "enp5s0"; # your network, as `ip link` shows it
};
```

**3. Rebuild, then pair:**

```console
$ iclip-setup
On the iPhone, turn on Settings > Privacy & Security > Developer Mode.
Press Enter when it is on, or type r if it is missing:
Waiting for the iPhone. Choose "my-pc" there.
192.168.1.20 is asking to pair.

    PIN: 123456

Paired with iPhone.
Connecting; the first time takes a minute or two. Keep the iPhone unlocked.
Done. Copy something on either side and paste it on the other.
```

That is all. `iclip-setup forget` deletes the pairing again.

<details>
<summary>More options</summary>

| `services.iclip.` | |
| --- | --- |
| `networks` | The only addresses that the bridge may reach. Default: all private IPv4 networks. Yours alone is tighter: `[ "192.168.1.0/24" ]` |
| `computerName` | The name on the iPhone while pairing. Default: the host name |
| `keyProtection` | What encrypts the key on disk: `"tpm2"` (default) or `"host"`, [without a TPM](#without-a-tpm) |
| `openFirewall` | Opens the two ports it needs, on `interface` only. Default: `true` |
| `pairingPort` | Default: 49217 |
| `developerImage`, `package` | To use your own |

If your system forgets its files at each boot, keep `/var/lib/iclip`.

</details>

### Without a TPM

`services.iclip.keyProtection = "host";` encrypts the key with a secret of the system,
`/var/lib/systemd/credential.secret`, which only root can read. It is weaker: whoever can read the whole
disk, also from another operating system on the same computer, can decrypt the key, unless the disk is
encrypted. If your system forgets its files at each boot, keep that file too.

### Other distributions

[Releases](https://github.com/abdulrahman1s/iclip/releases) have the program for x86 and ARM, without
dependencies. There is no installer yet: you would have to write the systemd units of
[module.nix](nix/module.nix), the steps of [setup.nix](nix/setup.nix) and the downloads of
[developer-image.nix](nix/developer-image.nix) for your system. Nobody has tried that.

## macOS

A Mac needs nothing from here to share with an iPhone. Apple's
[Universal Clipboard](https://support.apple.com/102430) does that, and iclip does not get in its way.

| Between | |
| --- | --- |
| iPhone and Mac | Universal Clipboard, built in |
| iPhone and Linux | **iclip** |
| Mac and Linux | Not supported. iclip talks to iPhones only |
| A Mac that runs Linux | Not tested. Macs have no TPM: see [without a TPM](#without-a-tpm) |

## Good to know

- **A locked iPhone sleeps** and rarely answers. The newest copy waits, and arrives once it wakes up.
- **Files and formatted text** are not shared, except pictures: copying a picture file sends the picture.
  If you copy several, only the first one is sent.
- **Very large photos** are scaled down until they fit.

## Security

Pairing gives a key that opens the developer services of the iPhone, which can do far more than read a
clipboard. So the program that has the key is not the one on your desktop:

```mermaid
flowchart LR
  phone[iPhone] <-- encrypted tunnel --> bridge["Bridge<br>own system user, has the key"]
  bridge <-- "text and pictures only" --> session["Session<br>your user, has the clipboard"]
```

- **Your programs cannot read the key.** It belongs to another user. On the disk it is encrypted by the
  TPM, which makes a copy of it useless on another computer ([without a TPM](#without-a-tpm), less than that).
- **The bridge can do little else.** It has no privileges, cannot see your files, and cannot reach the internet.
- **The iPhone proves who it is** at each connection. An impostor is refused before it learns anything.
- **Pairing needs the PIN**, and is only possible while `iclip-setup` runs.

What this does not stop:

- **Root** on your computer can use the key.
- **Every program on your desktop** can read the clipboard, as always. That now includes what you copy on the iPhone.
- **Developer Mode** makes the iPhone a little less strict: it allows debugging, and apps signed for development.

One service does use the internet. After the iPhone restarts, it asks Apple to sign the
[developer image](nix/developer-image.nix) for it, as Xcode does. The clipboard service is part of that image.

## If it does not work

| | |
| --- | --- |
| The iPhone does not list the computer | Both must be in the same network, and the router must not keep Wi-Fi and cable apart ("client isolation") |
| `the phone is not on this network` | Unlock the iPhone. If it stays, check `interface` and `networks` |
| It stopped after an iOS update | The protocols are Apple's and not documented, so an update can break them. Look for a newer iclip |

The logs say more:

```console
$ journalctl -u iclip -u iclip-image -n 50   # the bridge
$ journalctl --user -u iclip -n 50           # the desktop's side
```

## What is tested

| | |
| --- | --- |
| The program, on x86 and ARM | In CI, with a stand-in for an iPhone, and with impostors |
| Module, pairing and Wayland clipboard | In CI, in virtual machines, on x86 only |
| A real iPhone | By hand, on one NixOS computer with iOS 27 and niri: text. Pictures were only tested without an iPhone |

## Development

```console
$ nix develop       # all tools
$ cargo fmt --check
$ cargo clippy --locked --all-targets -- --deny warnings
$ cargo test --locked
$ nix flake check   # also the virtual machines
```

`vendor/idevice` is [idevice](https://github.com/jkcoxson/idevice) with [one patch](vendor/idevice.patch), which makes the
iPhone prove its identity. Change both together: a check compares them.

Commits follow [Conventional Commits](https://www.conventionalcommits.org): a `feat:` or
`fix:` on `main` becomes a release once all checks pass.

## Credits

- [idevice](https://github.com/jkcoxson/idevice) by Jackson Coxson speaks Apple's pairing and tunnel protocols.
- [continuity-rs](https://github.com/ksc98/continuity-rs) by ksc98 showed how to reach the iPhone's clipboard. The code
  for it here [follows theirs](licenses/LICENSE-continuity-rs.txt).
- The released programs contain [libheif](https://github.com/strukturag/libheif) and
  [libde265](https://github.com/strukturag/libde265) (LGPL-3.0). `nix build .#static` builds them again, also with your changes.

iclip is not made or supported by Apple.

## License

[MIT](LICENSE)
