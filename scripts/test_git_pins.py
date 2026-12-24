"""Git revisions stay aligned across the two Cargo workspaces."""
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import git_pins as pins


OLD, NEW = "a" * 40, "b" * 40
ENGINE = 'git = "https://example.org/roomkit-rs", rev = "' + OLD + '"'
GUI = 'git = "https://example.org/roomkit-gui", rev = "' + OLD + '"'


def package(name, repo):
    return f'[[package]]\nname = "{name}"\nsource = "git+https://example.org/{repo}?rev={OLD}#{OLD}"\n'


def example():
    engine = package("roomkit", "roomkit-rs")
    gui = package("roomkit-gui", "roomkit-gui")
    return {
        pins.CLI: f'[dependencies]\nroomkit = {{ {ENGINE} }}\n'
                  f'[dev-dependencies]\nhelper = {{ {ENGINE}, package = "test-helper" }}\n',
        pins.HOOKS: "",
        pins.DESKTOP: f'[workspace.dependencies]\nroomkit-gui = {{ {GUI} }}\n',
        pins.LOCKS[0]: engine + package("test-helper", "roomkit-rs"),
        pins.LOCKS[1]: engine + gui,
    }


class RevisionTests(unittest.TestCase):
    def test_all_sections_require_full_revisions(self):
        for section in ["target.'cfg(unix)'.dependencies", "dev-dependencies", "build-dependencies",
                        "workspace.dependencies", "patch.crates-io", 'patch."https://example.org"']:
            with self.subTest(section=section):
                files = example()
                files[pins.HOOKS] = f'[{section}]\nextra = {{ git = "https://example.org", rev = "abc" }}'
                with self.assertRaisesRegex(ValueError, "extra"):
                    pins.check(files)

    def test_replacing_one_repository_preserves_unrelated_pins_and_comments(self):
        files = example()
        files[pins.CLI] += f'# {ENGINE}\n'
        pins.check(files)
        proposed = pins.revised(files, [f"roomkit-rs={NEW}"])
        self.assertEqual(proposed[pins.CLI].count(NEW), 2)
        self.assertIn(f'# {ENGINE}\n', proposed[pins.CLI])
        self.assertEqual(proposed[pins.DESKTOP], files[pins.DESKTOP])
        with self.assertRaisesRegex(ValueError, "conflicting revision"):
            pins.check(files | proposed)

    def test_inconsistent_patch_or_transitive_revision_fails(self):
        files = example()
        files[pins.DESKTOP] += f'[patch.crates-io]\nroomkit = {{ {ENGINE.replace(OLD, NEW)} }}'
        with self.assertRaisesRegex(ValueError, "different revision"):
            pins.check(files)
        files = example()
        files[pins.LOCKS[1]] += package("extra", "roomkit-rs").replace(OLD, NEW)
        with self.assertRaisesRegex(ValueError, "conflicting revision"):
            pins.check(files)

    def test_only_the_windows_accounts_take_a_second_revision(self):
        auth = 'git = "https://example.org/roomkit-auth", rev = "' + OLD + '"'
        files = example()
        files[pins.CLI] += (f"[target.'cfg(unix)'.dependencies]\nroomkit-auth = {{ {auth} }}\n"
                            f"[target.'cfg(windows)'.dependencies]\n{pins.WINDOWS_AUTH} = "
                            f'{{ package = "roomkit-auth", {auth.replace(OLD, NEW)} }}\n')
        both = package("roomkit-auth", "roomkit-auth")
        both += both.replace(OLD, NEW)
        for lock in pins.LOCKS:
            files[lock] += both
        pins.check(files)
        files[pins.LOCKS[1]] += both.replace(NEW, "c" * 40)
        with self.assertRaisesRegex(ValueError, "conflicting revision"):
            pins.check(files)

    def test_rejects_unknown_ambiguous_and_partial_updates(self):
        for args in [[f"other={NEW}"], ["roomkit-rs=main"], [f"roomkit-rs={NEW}"] * 2]:
            with self.subTest(args=args), self.assertRaises(ValueError):
                pins.revised(example(), args)

    def test_restore_manifests_and_locks_if_desktop_resolution_fails(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            files = example()
            for path, content in files.items():
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_text(content)

            def resolve(command, **kwargs):
                lock = Path(command[command.index("--manifest-path") + 1]).with_suffix(".lock")
                (root / lock).write_text("partially resolved")
                if lock == pins.LOCKS[1]:
                    raise subprocess.CalledProcessError(1, command)

            with patch.object(subprocess, "run", side_effect=resolve), self.assertRaises(subprocess.CalledProcessError):
                pins.update(root, [f"roomkit-rs={NEW}"])
            self.assertEqual(pins.read_files(root), files)
