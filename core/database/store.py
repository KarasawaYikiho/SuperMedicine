"""SQLite-based database class for persistent storage.

This module provides a thread-safe SQLite database wrapper with context manager
support and automatic table creation for users, sessions, agents, and plugins.
"""

from __future__ import annotations

import sqlite3
import threading
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Generator


class Database:
    """SQLite database wrapper with thread-safe connection handling.

    Usage:
        # As context manager (recommended)
        with Database() as db:
            db.execute("INSERT INTO sessions ...")

        # Manual lifecycle
        db = Database()
        db.connect()
        try:
            db.execute("SELECT * FROM sessions")
        finally:
            db.disconnect()
    """

    # Schema for core tables
    SCHEMA_SQL = """
    CREATE TABLE IF NOT EXISTS users (
        id TEXT PRIMARY KEY,
        username TEXT UNIQUE NOT NULL,
        email TEXT,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
        updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );

    CREATE TABLE IF NOT EXISTS sessions (
        id TEXT PRIMARY KEY,
        data TEXT NOT NULL DEFAULT '{}',
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
        updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );

    CREATE TABLE IF NOT EXISTS agents (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        state TEXT NOT NULL DEFAULT '{}',
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
        updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );

    CREATE TABLE IF NOT EXISTS plugins (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        version TEXT,
        config TEXT NOT NULL DEFAULT '{}',
        enabled BOOLEAN DEFAULT 1,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
        updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );

    CREATE TABLE IF NOT EXISTS migrations (
        version INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    """

    def __init__(self, db_path: str | Path | None = None):
        """Initialize database with optional custom path.

        Args:
            db_path: Path to SQLite database file. Defaults to .supermedicine/data.db
        """
        if db_path is None:
            db_path = Path(".supermedicine") / "data.db"
        self._db_path = Path(db_path)
        self._local = threading.local()
        self._lock = threading.RLock()
        self._connections: set[sqlite3.Connection] = set()

    @property
    def path(self) -> Path:
        """Return the database file path."""
        return self._db_path

    def _get_connection(self) -> sqlite3.Connection:
        """Get or create the current thread's registered connection."""
        with self._lock:
            connection = getattr(self._local, "connection", None)
            if connection is None or connection not in self._connections:
                self._db_path.parent.mkdir(parents=True, exist_ok=True)
                connection = sqlite3.connect(str(self._db_path), check_same_thread=False)
                try:
                    connection.row_factory = sqlite3.Row
                    connection.execute("PRAGMA journal_mode=WAL")
                except BaseException:
                    connection.close()
                    raise
                self._connections.add(connection)
                self._local.connection = connection
            return connection

    def connect(self) -> None:
        """Establish database connection and create tables."""
        with self._lock:
            if getattr(self._local, "transaction_depth", 0):
                raise RuntimeError("Cannot initialize schema during an active database transaction")
            self._init_schema(self._get_connection())

    def disconnect(self) -> None:
        """Close every registered handle after the caller stops its workers."""
        with self._lock:
            if getattr(self._local, "transaction_depth", 0):
                raise RuntimeError("Cannot disconnect during an active database transaction")
            for connection in tuple(self._connections):
                connection.close()
                self._connections.remove(connection)
            self._local.connection = None

    def _init_schema(self, conn: sqlite3.Connection) -> None:
        """Initialize database schema."""
        conn.executescript(self.SCHEMA_SQL)
        conn.commit()

    def execute(self, sql: str, params: tuple[Any, ...] | None = None) -> sqlite3.Cursor:
        """Execute a SQL statement.

        Args:
            sql: SQL statement to execute
            params: Optional parameters for the SQL statement

        Returns:
            Cursor object with results
        """
        with self._lock:
            conn = self._get_connection()
            owned = not getattr(self._local, "transaction_depth", 0)
            try:
                cursor = conn.execute(sql, params or ())
                if owned and conn.in_transaction:
                    conn.commit()
                return cursor
            except BaseException:
                # Do not leave an implicit transaction for the next caller
                # (including a subsequent SELECT) to commit accidentally.
                if owned and conn.in_transaction:
                    conn.rollback()
                raise

    def executemany(self, sql: str, params_list: list[tuple[Any, ...]]) -> sqlite3.Cursor:
        """Execute a SQL statement with multiple parameter sets.

        Args:
            sql: SQL statement to execute
            params_list: List of parameter tuples

        Returns:
            Cursor object
        """
        # SQLite executes each row separately. A nested savepoint also keeps
        # a caught mid-batch failure from committing the successful prefix.
        with self.transaction() as conn:
            return conn.executemany(sql, params_list)

    def fetchone(self, sql: str, params: tuple[Any, ...] | None = None) -> dict[str, Any] | None:
        """Execute SQL and return a single row as dict.

        Args:
            sql: SQL query
            params: Optional parameters

        Returns:
            Dictionary of column values or None if no results
        """
        with self._lock:
            cursor = self.execute(sql, params)
            try:
                row = cursor.fetchone()
                return dict(row) if row is not None else None
            finally:
                cursor.close()

    def fetchall(self, sql: str, params: tuple[Any, ...] | None = None) -> list[dict[str, Any]]:
        """Execute SQL and return all rows as list of dicts.

        Args:
            sql: SQL query
            params: Optional parameters

        Returns:
            List of dictionaries with column values
        """
        with self._lock:
            cursor = self.execute(sql, params)
            try:
                return [dict(row) for row in cursor]
            finally:
                cursor.close()

    @contextmanager
    def transaction(self, *, immediate: bool = False) -> Generator[sqlite3.Connection, None, None]:
        """Commit atomically, including calls through the database wrapper.

        Nested scopes use SQLite savepoints. An immediate outer scope reserves
        the write transaction before reading migration state.
        """
        with self._lock:
            conn = self._get_connection()
            depth = getattr(self._local, "transaction_depth", 0)
            savepoint = f"sm_nested_{depth}"
            if depth:
                conn.execute(f"SAVEPOINT {savepoint}")
            else:
                conn.execute("BEGIN IMMEDIATE" if immediate else "BEGIN")
            self._local.transaction_depth = depth + 1
            try:
                yield conn
                if depth:
                    conn.execute(f"RELEASE SAVEPOINT {savepoint}")
                else:
                    conn.commit()
            except BaseException:
                if depth:
                    conn.execute(f"ROLLBACK TO SAVEPOINT {savepoint}")
                    conn.execute(f"RELEASE SAVEPOINT {savepoint}")
                else:
                    conn.rollback()
                raise
            finally:
                self._local.transaction_depth = depth

    def __enter__(self) -> Database:
        """Context manager entry."""
        self.connect()
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        """Context manager exit."""
        self.disconnect()
