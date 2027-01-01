"""SuperMedicine Web API server with domain-based route registration."""

from __future__ import annotations

import logging
import sys
from pathlib import Path
from typing import Any
from uuid import uuid4

from core.services import (
    AgentHarnessService,
    ExperimentToolService,
    ExperienceEvolutionService,
    LLMService,
    PaperRAGService,
    PermissionLogSystemService,
    WorkspaceService,
)

logger = logging.getLogger(__name__)


def _ensure_fastapi() -> None:
    try:
        import fastapi  # noqa: F401
        import uvicorn  # noqa: F401
    except ImportError as exc:
        raise ImportError(
            "Web GUI requires 'fastapi' and 'uvicorn'. Re-run the bundled "
            "SuperMedicine installer, or from a source checkout run: "
            'python -m pip install -e "."'
        ) from exc


def _install_web_security(app: Any, auth_token: str | None) -> None:
    from urllib.parse import unquote
    from core.web.errors import APIError, api_error_response, install_api_error_handlers
    install_api_error_handlers(app)

    @app.middleware("http")
    async def authenticate_remote_api(request: Any, call_next: Any) -> Any:
        request_id = str(uuid4())
        request.state.request_id = request_id
        raw_path = request.scope.get("raw_path", b"")
        encoded_path = raw_path.decode("ascii", errors="ignore") if isinstance(raw_path, bytes) else str(raw_path)
        artifact_prefix = "/api/v1/self-evolution/"
        if encoded_path.startswith(artifact_prefix):
            from core.web.security import validate_artifact_id
            try:
                artifact_tail = encoded_path[len(artifact_prefix) :]
                if artifact_tail.endswith("/confirm"):
                    artifact_tail = artifact_tail[: -len("/confirm")]
                validate_artifact_id(unquote(artifact_tail))
            except APIError as exc:
                return api_error_response(exc, request_id=request_id)
        api_path = request.url.path == "/api/v1" or request.url.path.startswith("/api/v1/")
        if auth_token is not None and api_path:
            from core.web.security import verify_bearer_header
            authorization = request.headers.get("authorization")
            if not authorization:
                return api_error_response(APIError(401, "authentication_required", "Bearer authentication is required", headers={"WWW-Authenticate": "Bearer"}), request_id=request_id)
            if not verify_bearer_header(authorization, auth_token):
                return api_error_response(APIError(403, "invalid_authentication", "Bearer authentication failed"), request_id=request_id)
        response = await call_next(request)
        logger.info(
            "%s %s status=%s",
            request.method,
            request.url.path,
            response.status_code,
            extra={"surface": "WEB", "event": "WEB_REQUEST_COMPLETED"},
        )
        response.headers.setdefault("X-Request-ID", request_id)
        return response


def create_app(*, auth_token: str | None = None, shutdown_callback: Any = None, paths: Any = None, application: Any = None) -> Any:
    """Create the FastAPI application and register domain route adapters."""
    _ensure_fastapi()
    from fastapi import FastAPI
    from core import API_VERSION
    from core.application import ApplicationFacade
    from core.runtime_paths import RuntimePaths
    from core.web import routes
    from core.web.runtime import WebRuntime

    resolved_paths = paths or getattr(application, "paths", None) or RuntimePaths.resolve_for_command()
    resolved_application = application or ApplicationFacade(resolved_paths)
    app = FastAPI(
        title="SuperMedicine Web API",
        version=API_VERSION,
        description="SuperMedicine browser and desktop GUI API",
    )
    app.state.paths = resolved_paths
    app.state.application = resolved_application
    _install_web_security(app, auth_token)
    runtime = WebRuntime(
        {
            "agent_harness": AgentHarnessService,
            "experiment_tool": lambda project_root: ExperimentToolService(
                project_root,
                resource_root=resolved_paths.resource_root,
                config_path=resolved_paths.config_path,
            ),
            "experience_evolution": lambda project_root: ExperienceEvolutionService(
                project_root, config_path=resolved_paths.config_path
            ),
            "llm": lambda project_root: LLMService(
                project_root, config_path=resolved_paths.config_path
            ),
            "paper_rag": lambda project_root: PaperRAGService(
                project_root, config_path=resolved_paths.config_path
            ),
            "permission_log_system": lambda project_root: PermissionLogSystemService(
                project_root, config_path=resolved_paths.config_path,
                resource_root=resolved_paths.resource_root,
            ),
            "workspace": lambda project_root: WorkspaceService(
                project_root, config_path=resolved_paths.config_path
            ),
        },
        project_root=resolved_paths.project_root,
        resource_root=resolved_paths.resource_root,
        application=resolved_application,
        auth_token=auth_token,
        shutdown_callback=shutdown_callback,
    )
    app.state.runtime = runtime
    app.router.add_event_handler("shutdown", runtime.close)
    registrars = (
        routes.register_status_routes,
        routes.register_workspace_paper_routes,
        routes.register_experience_tool_routes,
        routes.register_llm_permission_routes,
        routes.register_log_experiment_routes,
        routes.register_multi_agent_routes,
        routes.register_agent_evolution_routes,
        routes.register_diagnostic_routes,
        routes.register_websocket_routes,
        routes.register_static_routes,
    )
    for register in registrars:
        register(app, runtime)
    return app


def start_server(host: str = "127.0.0.1", port: int = 8000, *, reload: bool = False, auth_token_file: str | Path | None = None) -> None:
    _ensure_fastapi()
    import uvicorn
    from core.web.security import is_loopback_host, load_remote_auth_token
    auth_token = load_remote_auth_token(host, auth_token_file)
    if auth_token is not None and reload:
        raise ValueError("--reload cannot be combined with authenticated Web startup")
    if not logger.hasHandlers():
        from core.logs.formatting import configure_console
        configure_console()
    # Keep the application formatter and avoid a second log containing query strings.
    logger.info("Starting SuperMedicine Web server on %s:%s", host, port, extra={"event": "WEB_SERVER_STARTED"})
    loop = "asyncio:SelectorEventLoop" if sys.platform == "win32" and is_loopback_host(host) else "auto"
    if reload:
        uvicorn.run(
            "core.web.server:create_server_app", host=host, port=port, reload=True,
            factory=True, log_config=None, access_log=False, loop=loop,
        )
        return
    server_holder: dict[str, Any] = {}
    def request_shutdown() -> None:
        server_holder["server"].should_exit = True
    app = create_app(auth_token=auth_token, shutdown_callback=request_shutdown)
    server = uvicorn.Server(uvicorn.Config(app, host=host, port=port, log_config=None, access_log=False, loop=loop))
    server_holder["server"] = server
    server.run()


def create_server_app():
    if not logger.hasHandlers():
        from core.logs.formatting import configure_console
        configure_console()
    return create_app()


def find_available_port(host: str = "127.0.0.1") -> int:
    import socket
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as server_socket:
        server_socket.bind((host, 0))
        return server_socket.getsockname()[1]
