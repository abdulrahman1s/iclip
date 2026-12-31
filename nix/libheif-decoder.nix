# Reads HEIC and nothing else: the full libheif brings encoders for many formats,
# which do not all build without shared libraries.
{ libheif, libde265 }:

libheif.overrideAttrs (old: {
  pname = "libheif-decoder";
  outputs = [ "out" ];
  buildInputs = [ libde265 ];
  propagatedBuildInputs = [ libde265 ];
  doCheck = false;
  postInstall = "";
  postFixup = "";
  cmakeFlags = [
    "--preset=release-noplugins"
    "-DBUILD_SHARED_LIBS=OFF"
    "-DBUILD_TESTING=OFF"
    "-DWITH_EXAMPLES=OFF"
    "-DWITH_GDK_PIXBUF=OFF"
    "-DWITH_X265=OFF"
    "-DWITH_AOM_DECODER=OFF"
    "-DWITH_AOM_ENCODER=OFF"
    "-DWITH_DAV1D=OFF"
    "-DWITH_LIBSHARPYUV=OFF"
    "-DWITH_LIBDE265=ON"
  ];
})
