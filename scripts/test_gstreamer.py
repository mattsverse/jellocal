import struct
import unittest

import gstreamer


def pe(imports, delayed):
    """A minimal 64-bit PE file importing `imports` and delay-loading `delayed`."""
    section_rva, section_raw = 0x1000, 0x200
    data = bytearray(section_raw + 0x400)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 0x3C, 0x40)
    data[0x40:0x44] = b"PE\0\0"
    coff = 0x44
    struct.pack_into("<HHIIIHH", data, coff, 0x8664, 1, 0, 0, 0, 240, 0)
    optional = coff + 20
    struct.pack_into("<H", data, optional, 0x20B)
    directories = optional + 112
    section = optional + 240
    struct.pack_into("<8sIIII", data, section, b".idata", 0x400, section_rva, 0x400, section_raw)

    names_at = 0x200
    def name(text):
        nonlocal names_at
        rva = section_rva + names_at
        raw = section_raw + names_at
        data[raw:raw + len(text) + 1] = text.encode() + b"\0"
        names_at += len(text) + 1
        return rva

    # Import descriptors (20 bytes, name at 12) at the section's start, then delay-load ones
    # (32 bytes, name at 4); each list ends with an all-zero descriptor.
    struct.pack_into("<II", data, directories + 8, section_rva, 20 * (len(imports) + 1))
    for i, dll in enumerate(imports):
        struct.pack_into("<I", data, section_raw + 20 * i + 12, name(dll))
    delay = 0x100
    struct.pack_into("<II", data, directories + 8 * 13, section_rva + delay, 32 * (len(delayed) + 1))
    for i, dll in enumerate(delayed):
        struct.pack_into("<I", data, section_raw + delay + 32 * i + 4, name(dll))
    return bytes(data)


class PeTests(unittest.TestCase):
    def test_lists_imported_and_delay_loaded_dlls(self):
        data = pe(["gstreamer-1.0-0.dll", "KERNEL32.dll"], ["glib-2.0-0.dll"])
        self.assertEqual(
            gstreamer.pe_imports(data),
            ["gstreamer-1.0-0.dll", "KERNEL32.dll", "glib-2.0-0.dll"],
        )

    def test_no_imports(self):
        self.assertEqual(gstreamer.pe_imports(pe([], [])), [])

    def test_rejects_what_isnt_a_pe_file(self):
        with self.assertRaises(ValueError):
            gstreamer.pe_imports(b"\x7fELF" + bytes(200))


class OtoolTests(unittest.TestCase):
    def test_lists_rpath_libraries_once_across_architectures(self):
        output = """libgstmatroska.dylib (architecture x86_64):
\t@rpath/libgstmatroska.dylib (compatibility version 0.0.0, current version 0.0.0)
\t@rpath/libgstreamer-1.0.0.dylib (compatibility version 2810.0.0, current version 2810.0.0)
\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1356.0.0)
libgstmatroska.dylib (architecture arm64):
\t@rpath/libgstmatroska.dylib (compatibility version 0.0.0, current version 0.0.0)
\t@rpath/libgstreamer-1.0.0.dylib (compatibility version 2810.0.0, current version 2810.0.0)
"""
        self.assertEqual(
            gstreamer.parse_otool(output),
            ["libgstmatroska.dylib", "libgstreamer-1.0.0.dylib"],
        )


class CheckTests(unittest.TestCase):
    def test_a_full_report_misses_nothing(self):
        report = "".join(
            f"{kind}: {' '.join(names)} extra\n" for kind, names in gstreamer.REQUIRED.items()
        )
        self.assertEqual(gstreamer.missing_formats(report), [])

    def test_names_what_a_report_leaves_out(self):
        report = "containers: mkv\nvideo: h264 hevc\n"
        missing = gstreamer.missing_formats(report)
        self.assertIn("containers mp4", missing)
        self.assertIn("video av1", missing)
        self.assertIn("audio aac", missing)
        self.assertNotIn("containers mkv", missing)


class PluginTests(unittest.TestCase):
    def test_windows_extraction_includes_build_inputs_and_every_packaged_plugin(self):
        paths = [
            r"lib\gstreamer-1.0.lib",
            r"lib/pkgconfig\gstreamer-1.0.pc",
            r"include/ass\ass.h",
            r"include\ass\ass_types.h",
            r"bin\ass-9.dll",
            r"share/licenses/libass\COPYING",
            *gstreamer.LOADED["windows"],
            gstreamer.SCANNER["windows"],
            *(f"lib/gstreamer-1.0\\gst{name}.dll"
              for name in gstreamer.PLUGINS["common"] + gstreamer.PLUGINS["windows"]),
        ]
        for path in paths:
            with self.subTest(path=path):
                self.assertRegex("{app}/" + path, gstreamer.WINDOWS_FILES)
        for path in (r"{app}/bin\ass-9.pdb", r"{app}/lib\libass.a", r"{tmp}\setup.dll"):
            self.assertNotRegex(path, gstreamer.WINDOWS_FILES)

    def test_each_plugin_is_listed_once(self):
        for system in ("macos", "windows"):
            names = gstreamer.PLUGINS["common"] + gstreamer.PLUGINS[system]
            with self.subTest(system=system):
                self.assertEqual(len(names), len(set(names)))

    def test_every_download_is_pinned(self):
        for system, downloads in gstreamer.DOWNLOADS.items():
            for url, sha256, _ in downloads:
                with self.subTest(url=url):
                    self.assertIn(gstreamer.VERSION, url)
                    self.assertRegex(sha256, r"^[0-9a-f]{64}$")


if __name__ == "__main__":
    unittest.main()
