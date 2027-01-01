# iclip-setup: pairs with the iPhone, and forgets it again.
{
  lib,
  writeShellApplication,
  coreutils,
  gnugrep,
  iproute2,
  jq,
  libimobiledevice,
  systemd,

  program,
  hardening,
  computerName,
  interface,
  keyProtection,
  port,
  user,
  key,
}:

let
  properties = lib.concatLists (
    lib.mapAttrsToList (
      name: value:
      map (
        item: "--property=${name}=${if lib.isBool item then lib.boolToYesNo item else toString item}"
      ) (lib.toList value)
    ) hardening
  );
in
writeShellApplication {
  name = "iclip-setup";
  runtimeInputs = [
    coreutils
    gnugrep
    iproute2
    jq
    libimobiledevice
    systemd
  ];
  text = ''
    key=${key}
    interface=${lib.escapeShellArg interface}
    name=${lib.escapeShellArg computerName}

    if [ "''${1:-}" != forget ] && [ $# -gt 0 ]; then
      echo "usage: iclip-setup [forget]" >&2
      exit 2
    fi

    if [ "$(id -u)" != 0 ]; then
      exec /run/wrappers/bin/sudo "$0" "$@"
    fi

    if [ "''${1:-}" = forget ]; then
      systemctl stop iclip.socket iclip.service
      rm -f "$key"
      echo "Deleted here. Also remove \"$name\" on the iPhone, where it was paired."
      exit
    fi

    address=$(ip -json -4 address show dev "$interface" scope global | jq -r '.[0].addr_info[0].local // empty')
    if [ -z "$address" ]; then
      echo "$interface has no IPv4 address. Is services.iclip.interface right?" >&2
      exit 1
    fi

    if [ -t 0 ]; then
      echo "On the iPhone, turn on Settings > Privacy & Security > Developer Mode."
      while read -rp "Press Enter when it is on, or type r if it is missing: " answer && [ -n "$answer" ]; do
        read -rp "Connect the iPhone with a cable, unlock it, tap Trust, then press Enter. "
        idevicepair pair || true
        idevicedevmodectl reveal || true
      done
    fi

    # The key goes from the pairing process into the encryption, and never to a
    # disk in the clear. No PCRs: a firmware update must not lose it.
    trap 'rm -f "$key.new"' EXIT
    umask 077
    systemd-run --quiet --pipe --wait --collect --uid=iclip --gid=iclip \
      --setenv=ICLIP_ADDRESS="$address:${toString port}" \
      --setenv=ICLIP_NAME="$name" \
      --setenv=ICLIP_INTERFACE="$interface" \
      ${lib.escapeShellArgs properties} \
      ${program} pair \
      | systemd-creds encrypt --with-key=${keyProtection} ${lib.optionalString (keyProtection == "tpm2") "--tpm2-pcrs="} --name=pairing - "$key.new"
    mv "$key.new" "$key"

    since=@$(date +%s)
    log() {
      journalctl --quiet --output=cat --since="$since" -u iclip.service -u iclip-image.service
    }
    systemctl stop iclip.service
    systemctl restart iclip.socket
    systemctl --user --machine=${lib.escapeShellArg user}@ restart iclip.service || true
    echo "Connecting; the first time takes a minute or two. Keep the iPhone unlocked."
    for _ in {1..90}; do
      if log | grep -q "Connected to the phone"; then
        echo "Done. Copy something on either side and paste it on the other."
        exit
      fi
      sleep 2
    done
    echo "Paired, but not connected yet. What happened:" >&2
    log | tail -n 20 >&2
    exit 1
  '';
}
