"""Local HTTP client + actual HA service schema checks; no Home Assistant instance."""
import ast
import asyncio
import importlib.util
from pathlib import Path
from types import SimpleNamespace

import aiohttp
from aiohttp import web
import pytest
import voluptuous as vol

ROOT = Path(__file__).resolve().parents[1]
INTEGRATION = ROOT / "custom_components/tv_launcher_bridge"
spec = importlib.util.spec_from_file_location("bridge_api", INTEGRATION / "api.py")
api_module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(api_module)


def test_typed_client_preserves_clarification_and_get_metadata():
    async def run():
        received = []

        async def handler(request):
            received.append((request.method, request.path, dict(request.query), request.headers.get("Authorization")))
            return web.json_response({"ok": True, "status": "ambiguous", "choices": [{"item_id": "m"}, {"item_id": "s"}]})

        app = web.Application()
        app.router.add_route("*", "/{path:.*}", handler)
        runner = web.AppRunner(app)
        await runner.setup()
        site = web.TCPSite(runner, "127.0.0.1", 0)
        await site.start()
        port = site._server.sockets[0].getsockname()[1]
        try:
            async with aiohttp.ClientSession() as session:
                api = api_module.BridgeApi(session, "127.0.0.1", port, "fixture-token")
                result = await api.watch("avatar", media_type="Series", item_id="series&id", user_id="user", mode="resume")
                assert result["status"] == "ambiguous"
                assert len(result["choices"]) == 2
                await api.jellyfin_play("Avatar", media_type="Movie", mode="start")
                await api.media_catalog("user")
                await api.resolve_media("avatar", "user", media_type="Movie")
                await api.watch("Legacy", 2, 3)
                await api.watch_sitcom(True)
                await api.watch("Film", media_type="Movie", item_id="movie", user_id="user")
                await api.watch("Show", media_type="Series", item_id="series", user_id="user")
        finally:
            await runner.cleanup()
        assert received[0] == ("POST", "/watch", {"show": "avatar", "media_type": "Series", "item_id": "series&id", "user_id": "user", "mode": "resume"}, "Bearer fixture-token")
        assert received[1][1] == "/jellyfin/play"
        assert received[2][:3] == ("GET", "/jellyfin/catalog", {"user_id": "user"})
        assert received[3][:3] == ("GET", "/jellyfin/resolve", {"show": "avatar", "user_id": "user", "media_type": "Movie"})
        assert received[4][2] == {"show": "Legacy", "season": "2", "episode": "3"}
        assert received[5][1] == "/watch/sitcom"
        assert received[6][2] == {"show": "Film", "media_type": "Movie", "item_id": "movie", "user_id": "user"}
        assert received[7][2] == {"show": "Show", "media_type": "Series", "item_id": "series", "user_id": "user"}
        assert all("mode" not in received[n][2] for n in (6, 7))
    asyncio.run(run())


def schemas():
    # Execute only the production schema assignments with real voluptuous, not HA boot code.
    tree = ast.parse((INTEGRATION / "__init__.py").read_text())
    selected = [node for node in tree.body if isinstance(node, ast.Assign)
                and any(isinstance(t, ast.Name) and t.id in {"ENTRY", "SCHEMAS"} for t in node.targets)]
    env = {"vol": vol, "cv": SimpleNamespace(string=str, boolean=bool)}
    exec(compile(ast.Module(body=selected, type_ignores=[]), "service-schemas", "exec"), env)
    return env["SCHEMAS"]


def test_actual_service_schema_accepts_legacy_and_typed_media():
    schema = schemas()["play_show"]
    assert schema({"show": "Legacy"})["turn_on"] is True
    for kind in ("Movie", "Series"):
        assert "mode" not in schema({"show": "Title", "media_type": kind})
    assert schema({"show": "avatar", "media_type": "Movie", "item_id": "movie", "user_id": "user", "mode": "resume"})["mode"] == "resume"
    assert schema({"item_id": "movie", "media_type": "Movie"})["show"] == ""
    for invalid in [{"show": "x", "media_type": "Episode"}, {"show": "x", "mode": "guess"}, {"show": "x", "season": -1}]:
        with pytest.raises(vol.Invalid):
            schema(invalid)


def test_clarification_does_not_refresh_or_contact_tv():
    tree = ast.parse((INTEGRATION / "__init__.py").read_text())
    coordinator = next(n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == "BridgeCoordinator")
    method = next(n for n in coordinator.body if isinstance(n, ast.AsyncFunctionDef) and n.name == "run")
    env = {"Any": object, "BridgeError": api_module.BridgeError, "HomeAssistantError": RuntimeError}
    exec(compile(ast.Module(body=[method], type_ignores=[]), "coordinator-run", "exec"), env)
    refreshed = []
    async def refresh():
        refreshed.append(True)
    async def result():
        return {"ok": True, "status": "ambiguous", "choices": ["movie", "series"]}
    c = SimpleNamespace(async_request_refresh=refresh)
    returned = asyncio.run(env["run"](c, result()))
    assert returned["status"] == "ambiguous"
    assert refreshed == []


def test_integration_copies_are_identical_and_compile():
    bundled = ROOT / "tv_launcher_bridge/ha_integration/custom_components/tv_launcher_bridge"
    for path in INTEGRATION.rglob("*"):
        if path.is_file() and "__pycache__" not in path.parts:
            assert path.read_bytes() == (bundled / path.relative_to(INTEGRATION)).read_bytes(), path
            if path.suffix == ".py":
                compile(path.read_text(), str(path), "exec")
