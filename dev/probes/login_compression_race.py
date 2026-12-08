import os, sys

# dev/probes/<this file> -> the repository root
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
from server_config import HOST, GAME_PORT, RCON_PORT, RCON_PASSWORD
import asyncio, sys, time, json
from mcagent.protocol.schema import load_schema
from mcagent.net.connection import Connection
from mcagent.net import login
async def join(i):
    sc=load_schema('1.21.1'); c=Connection(sc,HOST,GAME_PORT)
    try:
        await c.connect()
        await login.authenticate(c,f'Race{i%5}')
        await login.complete_configuration(c)
        await login.enter_play(c)
        await c.expect('position',timeout=15)
        await asyncio.sleep(0.4)
        return 'ok'
    except Exception as exc:
        return f'{type(exc).__name__}: {str(exc)[:90]} raw={c.decode_errors[-1][:80] if c.decode_errors else ""}'
    finally:
        await c.close()
async def m():
    for i in range(10):
        print(i, await join(i), flush=True)
asyncio.run(m())
