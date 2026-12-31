{
  lib,
  fetchurl,
  linkFarm,
}:

# Apple's developer image for iOS 27 (build 27C47), without which the phone does
# not offer its clipboard. Normally part of Xcode. The mirror need not be
# trusted: Apple signs a ticket for the digests in the manifest, and the phone
# checks the files against it. A much newer iOS may need a newer commit.
let
  commit = "d35005adb77a9912fcacda65873cd7f08fb72f7f";
  files =
    kind: hashes:
    linkFarm "ios-developer-image-${lib.toLower kind}" (
      lib.mapAttrs (
        name: hash:
        fetchurl {
          inherit name hash;
          url = "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/${commit}/PersonalizedImages/Xcode_iOS_DDI_${kind}/${name}";
        }
      ) hashes
    );
in
linkFarm "ios-developer-image" {
  # The phone says which of the two it takes.
  cryptex = files "Cryptex" {
    "BuildManifest.plist" = "sha256-gt+upjgMPE5Mny02ew+FJNPM82aa1c59Sk+EudrtYcs=";
    "Image.dmg" = "sha256-5LDeS9+F7arNAdpggT4Zqs4IxyestM6w5TCcej0tjOo=";
    "Image.dmg.cryptex_info" = "sha256-1MwqCsBeffBV5QihIRiPBG4MgR+1HfMZa0f6bSdjHfw=";
    "Image.dmg.root_hash" = "sha256-dXaF2j28DVcmgjWa6ftt3MU79G+a8Xg1nVWgPG1A9QA=";
    "Image.dmg.trustcache" = "sha256-1nm4q6ZcOzig7/tQxuZIZbz4NQG/YU4hK9E0NzG1QLo=";
  };
  personalized = files "Personalized" {
    "BuildManifest.plist" = "sha256-n+4fdz+uLIHzE9TgSHKnVtTM4oljVNYyHm1m+7m5GBY=";
    "Image.dmg" = "sha256-kOPOs9+zMfEzaogloDMFfKlHLtejJ7ua7fhsr3NLxR4=";
    "Image.dmg.trustcache" = "sha256-mjfSMcE6JnRaQNX3hsV9xrfqneQkP9GWq6AsvVdjcPU=";
  };
}
