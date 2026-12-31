{
  lib,
  stdenv,
  callPackage,
  pkg-config,
  libheif,
}:

callPackage ./libraries.nix { } {
  pname = "iclip";
  inherit ((lib.importTOML ../Cargo.toml).package) version;
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../examples
      ../src
      ../tests
      ../vendor/idevice
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ libheif ];
  # The static C++ library of nixpkgs does not work at a random address, and libde265
  # asks libgcc for what the processor can do.
  env = lib.optionalAttrs stdenv.hostPlatform.isStatic {
    RUSTFLAGS = "-C relocation-model=static -C link-arg=-lgcc";
  };

  meta = {
    description = "Shares the clipboard between an iPhone and a Linux desktop, over your own network";
    homepage = "https://github.com/abdulrahman1s/iclip";
    license = lib.licenses.mit;
    mainProgram = "iclip";
    platforms = lib.platforms.linux;
  };
}
