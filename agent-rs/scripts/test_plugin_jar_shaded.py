import io
from pathlib import Path
import unittest
from unittest import mock
import zipfile

import build_distribution as dist


class ShadedPluginJarTests(unittest.TestCase):
    def make_jar(self, omit=None, extra=None, bad_service=False):
        data = io.BytesIO()
        resources = dist.PLUGIN_DIR / "src/main/resources"
        entries = {
            "META-INF/MANIFEST.MF": (resources / "META-INF/MANIFEST.MF").read_bytes(),
            "OSGI-INF/service-declaration.xml": (resources / "OSGI-INF/service-declaration.xml").read_bytes(),
            "jaine.properties": dist.STOCK_CONFIG,
            **{f"se/jaine/{name}.class": b"synthetic" for name in dist.PLUGIN_CLASSES},
            **{name: b"synthetic" for name in dist.SHADED_CLASSES | dist.SHADED_RESOURCES},
            **dist.SHADED_SERVICES,
        }
        if bad_service:
            entries[next(iter(dist.SHADED_SERVICES))] = b"unexpected.Provider\n"
        if omit:
            entries.pop(omit)
        if extra:
            entries[extra] = b"unexpected"
        with zipfile.ZipFile(data, "w") as archive:
            for name, value in entries.items():
                archive.writestr(name, value)
        return data.getvalue()

    def read(self, data):
        original = Path.open

        def open_path(path, *args, **kwargs):
            return io.BytesIO(data) if path == Path("synthetic.jar") else original(path, *args, **kwargs)

        with mock.patch.object(Path, "open", new=open_path):
            return dist.read_plugin_jar("synthetic.jar")

    def test_accepts_valid_shaded_archive(self):
        data = self.make_jar()
        self.assertEqual(self.read(data), data)

    def test_rejects_missing_classes_license_or_services(self):
        for name in dist.SHADED_CLASSES | dist.SHADED_RESOURCES | dist.SHADED_SERVICES.keys():
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.read(self.make_jar(omit=name))

    def test_rejects_unsafe_entries_and_services(self):
        for name in ("se/conciliate/extensions/Framework.class", ".env",
                     "se/jaine/internal/jackson/secret.properties",
                     "se/jaine/internal/jackson/../../private.class",
                     "com/fasterxml/jackson/core/JsonFactory.class"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.read(self.make_jar(extra=name))
        with self.assertRaises(ValueError):
            self.read(self.make_jar(bad_service=True))


if __name__ == "__main__":
    unittest.main()
