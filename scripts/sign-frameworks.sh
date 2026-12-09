# Sourced by bundle-macos.sh and sign-macos.sh. `sign_frameworks APP CODESIGN-ARGS...` signs the
# code in APP's GStreamer framework, if it has one, innermost first and then the framework itself:
# signing the app doesn't sign the code inside it, and Apple's notary service rejects the app if
# anything in it is unsigned.
sign_frameworks() {
  local app="$1"
  shift
  local framework="$app/Contents/Frameworks/GStreamer.framework"
  [[ -d "$framework" ]] || return 0
  # The libraries, plugins and GIO modules, and the plugin scanner, GStreamer's one executable.
  find "$framework/Versions" -type f \( -name '*.dylib' -o -name '*.so' -o -name gst-plugin-scanner \) -print0 |
    xargs -0 codesign --force "$@"
  codesign --force "$@" "$framework"
}
