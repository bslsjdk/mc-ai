"""Shared endpoint configuration for manual and CI live-server probes."""
import os

HOST = os.environ.get("MCAI_SERVER_HOST", "127.0.0.1")
GAME_PORT = int(os.environ.get("MCAI_GAME_PORT", "25570"))
RCON_PORT = int(os.environ.get("MCAI_RCON_PORT", "25580"))
RCON_PASSWORD = os.environ.get("MCAI_RCON_PASSWORD", "mcagent")
