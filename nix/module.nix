# The key of the pairing opens the phone's developer services, so no program of
# the desktop user may get at it:
#
#   phone <-- tunnel --> iclip.service <-- socket --> iclip.service of the user
#                        (own user, holds   text and   (clipboard)
#                        the key)           images only
#
# On disk the key is encrypted by the TPM of this computer (see keyProtection for
# one without). systemd decrypts it for the bridge only.
{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.iclip;
  program = lib.getExe cfg.package;
  state = "/var/lib/iclip";
  key = "${state}/pairing.cred";
  socket = "/run/iclip.sock";

  hardening = import ./hardening.nix;
  # mDNS and the home network, never the internet.
  localOnly = {
    IPAddressDeny = "any";
    # One string, for systemd-run in setup.nix as well.
    IPAddressAllow = toString ([ "224.0.0.251" ] ++ cfg.networks);
  };
  bridge = {
    User = "iclip";
    Group = "iclip";
    LoadCredentialEncrypted = "pairing:${key}";
  };
in
{
  options.services.iclip = {
    enable = lib.mkEnableOption "the clipboard shared with an iPhone. Run `iclip-setup` once to pair";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "iclip.packages.\${system}.default";
      description = "The package to use.";
    };

    user = lib.mkOption {
      type = lib.types.str;
      example = "alice";
      description = "Whose clipboard is shared. Nobody else can open the connection to the phone.";
    };

    interface = lib.mkOption {
      type = lib.types.str;
      example = "enp5s0";
      description = "The network interface on which the iPhone is found, as `ip link` shows it.";
    };

    networks = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [
        "10.0.0.0/8"
        "172.16.0.0/12"
        "192.168.0.0/16"
      ];
      example = [ "192.168.1.0/24" ];
      description = "The only addresses that the bridge can reach. The iPhone has to be in one of these networks.";
    };

    keyProtection = lib.mkOption {
      type = lib.types.enum [
        "tpm2"
        "host"
      ];
      default = "tpm2";
      description = ''
        What encrypts the pairing key on disk, from the next `iclip-setup` on.
        `tpm2`: the TPM of this computer. `host`, for a computer without one, such
        as a Mac: a secret in `/var/lib/systemd/credential.secret` that only root
        can read. Whoever can read the whole disk can then decrypt the key, unless
        the disk is encrypted.
      '';
    };

    computerName = lib.mkOption {
      type = lib.types.str;
      default = config.networking.hostName;
      defaultText = lib.literalExpression "config.networking.hostName";
      description = "What the iPhone calls this computer while pairing.";
    };

    pairingPort = lib.mkOption {
      type = lib.types.port;
      default = 49217;
      description = "The TCP port for pairing. Only `iclip-setup` listens on it, while it runs.";
    };

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Open the port for pairing and the one of mDNS (UDP 5353), on `interface` only.";
    };

    developerImage = lib.mkOption {
      type = lib.types.package;
      default = pkgs.callPackage ./developer-image.nix { };
      defaultText = lib.literalExpression "pkgs.callPackage ./developer-image.nix { }";
      description = "Apple's developer image, which carries the clipboard service of the iPhone.";
    };
  };

  config = lib.mkIf cfg.enable {
    users.users.iclip = {
      isSystemUser = true;
      group = "iclip";
    };
    users.groups.iclip = { };

    environment.systemPackages = [
      (pkgs.callPackage ./setup.nix {
        inherit program key;
        inherit (cfg)
          computerName
          interface
          keyProtection
          user
          ;
        port = cfg.pairingPort;
        hardening = hardening // localOnly;
      })
    ];
    networking.firewall.interfaces.${cfg.interface} = lib.mkIf cfg.openFirewall {
      allowedTCPPorts = [ cfg.pairingPort ];
      allowedUDPPorts = [ 5353 ];
    };

    # Only root writes here.
    systemd.tmpfiles.rules = [ "d ${state} 0750 root iclip -" ];

    systemd.sockets.iclip = {
      description = "Clipboard shared with the iPhone";
      wantedBy = [ "sockets.target" ];
      unitConfig = {
        ConditionPathExists = key;
        RequiresMountsFor = state;
      };
      socketConfig = {
        ListenStream = socket;
        SocketUser = cfg.user;
        SocketMode = "0600";
      };
    };

    systemd.services.iclip = {
      description = "Clipboard bridge to the iPhone";
      # Waits for a running mount instead of asking for another.
      after = [ "iclip-image.service" ];
      onFailure = [ "iclip-image.service" ];
      # The session decides how often to try, and slows down.
      startLimitIntervalSec = 0;
      environment.ICLIP_INTERFACE = cfg.interface;
      serviceConfig = hardening // localOnly // bridge // { ExecStart = "${program} bridge"; };
    };

    # The phone forgets the image when it restarts. Apple signs each mount, so
    # unlike the bridge this needs the internet.
    systemd.services.iclip-image = {
      description = "Mount the developer image on the iPhone";
      unitConfig.ConditionPathExists = key;
      environment.ICLIP_INTERFACE = cfg.interface;
      serviceConfig =
        hardening
        // bridge
        // {
          Type = "oneshot";
          ExecStart = "${program} mount ${cfg.developerImage}";
          TimeoutStartSec = "5min";
        };
    };

    systemd.user.services.iclip = {
      description = "Clipboard shared with the iPhone";
      wantedBy = [ "graphical-session.target" ];
      partOf = [ "graphical-session.target" ];
      after = [ "graphical-session.target" ];
      unitConfig.ConditionUser = cfg.user;
      startLimitIntervalSec = 0; # never give up
      serviceConfig = {
        ExecStart = "${program} session ${socket}";
        Restart = "always";
        RestartSec = 10;
        LimitCORE = 0;
        MemoryDenyWriteExecute = true;
        NoNewPrivileges = true;
        RestrictAddressFamilies = "AF_UNIX";
        RestrictNamespaces = true;
        SystemCallArchitectures = "native";
        SystemCallFilter = "@system-service";
      };
    };
  };
}
