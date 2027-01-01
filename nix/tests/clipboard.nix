# The desktop's side with a real Wayland clipboard, and a stand-in for the bridge.
{ pkgs }:

pkgs.testers.runNixOSTest {
  name = "iclip-clipboard";

  nodes.computer = {
    users.users.alice = {
      isNormalUser = true;
      uid = 1000;
      linger = true;
    };
    programs.sway.enable = true;
    environment.systemPackages = [
      pkgs.python3
      pkgs.wl-clipboard
      (pkgs.callPackage ../package.nix { })
    ];
  };

  testScript = ''
    def start(unit, command):
        computer.succeed(
            f"systemd-run --uid=alice --unit={unit} -E XDG_RUNTIME_DIR=/run/user/1000 -E WAYLAND_DISPLAY=wayland-1"
            " -E WLR_BACKENDS=headless -E WLR_LIBINPUT_NO_DEVICES=1 -E WLR_RENDERER=pixman"
            f" --property=Environment=PATH=/run/current-system/sw/bin {command}"
        )

    def alice(command):
        return computer.succeed(
            "runuser -u alice -- env XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-1"
            f" timeout 20 sh -c '{command}'"
        )

    def sent(number):
        computer.wait_for_file(f"/tmp/got-{number}", timeout=30)
        return computer.succeed(f"head -c 100 /tmp/got-{number}")

    computer.wait_for_unit("user@1000.service")
    start("sway", "/run/current-system/sw/bin/sway -c /dev/null")
    computer.wait_for_file("/run/user/1000/wayland-1")
    start("bridge", "/run/current-system/sw/bin/python3 ${./bridge.py}")
    computer.wait_for_file("/tmp/bridge.sock")
    alice("printf before | wl-copy")
    start("session", "/run/current-system/sw/bin/iclip session /tmp/bridge.sock")
    computer.sleep(3)

    with subtest("copies are sent, but not what was copied before the start"):
        alice("printf hello | wl-copy")
        assert sent(1) == "Thello", sent(1)

    with subtest("passwords stay here"):
        alice("printf secret | wl-copy --sensitive")
        computer.sleep(2)
        computer.fail("test -e /tmp/got-2")

    with subtest("a copy from the phone can be pasted and is not sent back"):
        computer.succeed("printf Tfrom-phone > /tmp/new && chown alice /tmp/new && mv /tmp/new /tmp/send")
        computer.wait_until_succeeds(
            "runuser -u alice -- env XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-1"
            " timeout 5 wl-paste -n | grep -x from-phone",
            timeout=30,
        )
        # As a clipboard manager does, which drops our mark.
        alice("printf from-phone | wl-copy")
        computer.sleep(2)
        computer.fail("test -e /tmp/got-2")

    with subtest("large copies"):
        alice("head -c 3000000 /dev/zero | tr \\\\0 x | wl-copy")
        sent(2)
        assert computer.succeed("stat -c %s /tmp/got-2").strip() == "3000001"

    with subtest("a copied picture file is sent as the picture"):
        alice("printf not-really-a-picture > \"/tmp/a b.png\"")
        alice("printf \"file:///tmp/a%%20b.png\\r\\n\" | wl-copy -t text/uri-list")
        assert sent(3) == "Inot-really-a-picture", sent(3)

    with subtest("nothing is sent for other files"):
        alice("printf file:///etc/hostname | wl-copy -t text/uri-list")
        computer.sleep(2)
        computer.fail("test -e /tmp/got-4")
  '';
}
