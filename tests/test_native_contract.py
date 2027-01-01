"""Exercise the native application's actual DDL without compiling Rust."""

from __future__ import annotations

import re
import sqlite3
import unittest
from contextlib import closing
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def store(name: str) -> sqlite3.Connection:
    connection = sqlite3.connect(":memory:")
    connection.execute("PRAGMA foreign_keys=ON")
    connection.execute("PRAGMA trusted_schema=OFF")
    connection.executescript((ROOT / "src" / name / "schema.sql").read_text("utf-8"))
    if name == "library":
        connection.executescript((ROOT / "src/library/records.sql").read_text("utf-8"))
    return connection


@unittest.skipIf(sqlite3.sqlite_version_info < (3, 38), "Requires STRICT tables and unixepoch()")
class NativeStorageTests(unittest.TestCase):
    def test_private_evidence_cannot_cross_workspaces_or_survive_recreation(self) -> None:
        with closing(store("library")) as db:
            db.executemany("INSERT INTO workspaces(id,instance_id,display_name) VALUES(?,?,?)",
                           [("a", "one", "First"), ("b", "two", "Second")])
            paper = "f" * 64
            db.execute("INSERT INTO papers VALUES('a',?,'paper','.md','t','t',1,"
                       "'imported','[]',NULL,NULL,'','[]')", [paper])
            db.execute("INSERT INTO originals VALUES('a',?,?)", [paper, b"text"])
            db.execute("INSERT INTO pages VALUES('a',?,1,'text','d')", [paper])
            db.execute("INSERT INTO chunks VALUES(1,'a',?,1,0,4,1)", [paper])
            db.execute("INSERT INTO postings VALUES('a','text',1,1)")
            with self.assertRaises(sqlite3.IntegrityError):
                db.execute("INSERT INTO postings VALUES('b','text',1,1)")
            db.execute("INSERT INTO workspace_tools VALUES('a','stats.descriptive')")
            db.execute("INSERT INTO activity(workspace,run_id,summary) VALUES('a','r','ok')")
            db.execute("INSERT INTO study_records(id,workspace,template,title,fields) "
                       "VALUES(?,'a','custom','Archive','{}')", ["c" * 32])
            db.executemany("INSERT INTO notes(id,owner,title,summary,tags) VALUES(?,?,'t','s','[]')",
                           [("x", "a"), ("y", "b"), ("z", None)])
            db.execute("DELETE FROM workspaces WHERE id='a'")
            db.execute("INSERT INTO workspaces(id,instance_id,display_name) VALUES('a','three','New')")
            for table in ("papers", "originals", "pages", "chunks", "postings", "workspace_tools", "activity", "study_records"):
                self.assertEqual(db.execute(f"SELECT count(*) FROM {table}").fetchone(), (0,), table)
            self.assertEqual(db.execute("SELECT id FROM notes ORDER BY id").fetchall(), [("y",), ("z",)])
            self.assertEqual(db.execute("PRAGMA foreign_key_check").fetchall(), [])

    def test_review_transitions_are_atomic_and_scope_specific(self) -> None:
        with closing(store("library")) as db:
            db.execute("INSERT INTO workspaces(id,instance_id,display_name) VALUES('a','one','A')")
            insert = ("INSERT INTO recommendations(key,workspace,kind,instruction,bundle,digest)"
                      " VALUES(?,?,'markdown','same request','{}',?)")
            for key, owner in (("a", "a"), ("b", None)):
                db.execute(insert, (key * 32, owner, "d" * 64))
                with self.assertRaises(sqlite3.IntegrityError):
                    db.execute(insert, ("c" * 32, owner, "d" * 64))
            db.commit()
            with self.assertRaises(sqlite3.IntegrityError), db:
                db.execute("DELETE FROM recommendations WHERE workspace IS NULL")
                db.execute("UPDATE recommendations SET revision=2 WHERE workspace='a'")
            self.assertEqual(db.execute("SELECT count(*) FROM recommendations").fetchone(), (2,))
            change = ("UPDATE recommendations SET revision=2,confirmed_at='today'"
                      " WHERE workspace='a' AND revision=1 AND digest=?")
            for digest, count in (("wrong", 0), ("d" * 64, 1), ("d" * 64, 0)):
                self.assertEqual(db.execute(change, [digest]).rowcount, count)
            db.execute("DELETE FROM workspaces")
            self.assertEqual(db.execute("SELECT key FROM recommendations").fetchall(), [("b" * 32,)])

    def test_research_attempts_reject_replays_and_preserve_history(self) -> None:
        with closing(store("research")) as db:
            insert = ("INSERT INTO research_runs(id,workspace,fingerprint,multi,snapshot)"
                      " VALUES(?,'instance','same request',0,'{}')")
            db.execute(insert, ["first"])
            with self.assertRaises(sqlite3.IntegrityError):
                db.execute(insert, ["duplicate"])
            event = "INSERT INTO research_events VALUES('first',?,0,'running','dispatch',unixepoch(),0)"
            db.execute(event, [1])
            with self.assertRaises(sqlite3.IntegrityError):
                db.execute(event, [1])
            db.execute("UPDATE research_runs SET attempts=2 WHERE id='first'")
            db.execute(event, [2])
            close = "UPDATE research_runs SET state='completed' WHERE id='first' AND attempts=?"
            self.assertEqual(db.execute(close, [1]).rowcount, 0)
            self.assertEqual(db.execute(close, [2]).rowcount, 1)
            db.execute(insert, ["second"])
            self.assertEqual(db.execute("SELECT count(*) FROM research_events").fetchone(), (2,))
            db.execute("DELETE FROM research_runs WHERE id='first'")
            self.assertEqual(db.execute("SELECT count(*) FROM research_events").fetchone(), (0,))
            self.assertEqual(db.execute("PRAGMA quick_check").fetchall(), [("ok",)])


class NativeSourceTests(unittest.TestCase):
    def test_embedded_assets_exist_in_release_source(self) -> None:
        for source in (ROOT / "src").rglob("*.rs"):
            for relative in re.findall(r'include_(?:str|bytes)!\(\s*"([^"]+)"', source.read_text("utf-8")):
                asset = (source.parent / relative).resolve()
                self.assertTrue(asset.is_relative_to(ROOT) and asset.is_file(), asset)
                self.assertGreater(asset.stat().st_size, 0, asset)

    def test_rust_version_matches_python_package(self) -> None:
        def version(name: str) -> str:
            data = (ROOT / name).read_text("utf-8")
            match = re.search(r'^version\s*=\s*"([^"]+)"', data, re.MULTILINE)
            self.assertIsNotNone(match)
            return match.group(1)

        self.assertEqual(version("Cargo.toml"), re.sub(r"b(\d+)$", r"-beta.\1", version("pyproject.toml")))
