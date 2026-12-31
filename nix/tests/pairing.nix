# Two virtual machines: `iclip-setup` pairs with a stand-in for an iPhone, which
# then turns into an impostor. The clipboard service of a real iPhone is missing.
{ pkgs, module }:

let
  fakePhone = (pkgs.callPackage ../package.nix { }).overrideAttrs {
    pname = "fake-phone";
    doCheck = false;
    cargoBuildFlags = [ "--example=fake-phone" ];
    installPhase = "install -D target/*/release/examples/fake-phone $out/bin/fake-phone";
  };
in
pkgs.testers.runNixOSTest {
  name = "iclip-pairing";

  nodes.computer = {
    imports = [ module ];
    services.iclip = {
      enable = true;
      user = "alice";
      interface = "eth1";
      computerName = "Desk of Alice";
      networks = [ "192.168.1.0/24" ];
      developerImage = pkgs.emptyDirectory; # nothing to mount it on
    };
    users.users.alice.isNormalUser = true;
    virtualisation.tpm.enable = true;
    environment.systemPackages = [ pkgs.socat ];
  };

  nodes.phone = {
    environment.systemPackages = [ fakePhone ];
    networking.firewall.enable = false;
  };

  testScript = ''
    key = "/var/lib/iclip/pairing.cred"
    start_all()
    computer.wait_for_unit("multi-user.target")
    phone.wait_for_unit("multi-user.target")
    computer.fail("test -e /run/iclip.sock")

    with subtest("pairing with the PIN"):
        phone.succeed("systemd-run --unit=fake fake-phone 192.168.1.2 /tmp/pin")
        computer.succeed("systemd-run --unit=setup /run/current-system/sw/bin/iclip-setup")
        pin = computer.wait_until_succeeds("journalctl -o cat | grep -oP 'PIN: \\K\\d{6}'", timeout=60).strip()
        phone.succeed(f"echo {pin} > /tmp/pin.new && mv /tmp/pin.new /tmp/pin")
        phone.wait_until_succeeds("journalctl -o cat -u fake | grep 'PHONE PAIRED'", timeout=60)
        computer.wait_until_succeeds(f"test -s {key}", timeout=60)

    with subtest("the key stays out of reach"):
        computer.fail("grep -rl private_key /var/lib/iclip /tmp /var/tmp")
        computer.fail(f"runuser -u alice -- cat {key}")

    with subtest("only the chosen user opens the socket"):
        computer.wait_for_file("/run/iclip.sock")
        computer.fail("runuser -u nobody -- socat -u /dev/null UNIX-CONNECT:/run/iclip.sock")
        computer.succeed("systemd-run --uid=alice --unit=hold socat -u UNIX-CONNECT:/run/iclip.sock STDOUT")

    with subtest("the phone is found again and trusted"):
        phone.wait_until_succeeds("journalctl -o cat -u fake | grep 'impostor=false trusted=true'", timeout=90)
        computer.succeed("test -e /run/credentials/iclip.service/pairing")
        computer.fail("runuser -u alice -- cat /run/credentials/iclip.service/pairing")

    with subtest("an impostor is refused, and learns nothing"):
        phone.succeed("touch /tmp/impostor")
        phone.wait_until_succeeds("journalctl -o cat -u fake | grep 'impostor=true trusted=false'", timeout=90)
        phone.fail("journalctl -o cat -u fake | grep 'impostor=true trusted=true'")

    with subtest("forgetting"):
        computer.succeed("systemctl stop setup hold; iclip-setup forget")
        computer.fail(f"test -e {key}")
        computer.fail("systemctl is-active iclip.socket iclip.service")
  '';
}
