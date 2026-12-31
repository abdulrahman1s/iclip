# vendor/idevice is upstream with vendor/idevice.patch, and nothing else.
{ runCommand, fetchFromGitHub }:

let
  upstream = fetchFromGitHub {
    owner = "jkcoxson";
    repo = "idevice";
    rev = "b907d7887b8c71290970c94972ece1dc1d1bbe6a";
    hash = "sha256-VHxvOy/rotbMRuKxrY/hpRZDNMmvveImImDhbMXcpIg=";
  };
in
runCommand "iclip-vendor" { } ''
  cp -r ${upstream} upstream
  chmod -R u+w upstream
  patch -d upstream -p1 < ${../../vendor/idevice.patch}
  cp upstream/LICENSE.txt upstream/idevice/
  # The README is a link to the one of the whole project.
  rm -f upstream/idevice/{README.md,Cargo.lock}
  diff -r upstream/idevice ${../../vendor/idevice}
  touch $out
''
