# -*- coding: utf-8 -*-
"""OpenStudio SANA-Sprint worker (NVIDIA Sana-Sprint 0.6B / 1024px, diffusers).

Local HTTP worker on 127.0.0.1:8189 used by the OpenStudio PC app (and through it, the
Android app) for ultra-fast 1-4 step image generation. Runs on the ComfyUI portable Python.
"""
import io
import inspect
import json
import os
import sys
import threading
import time
import traceback
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs

HOST = "127.0.0.1"
PORT = 8189
# Everything is resolved relative to this script, which lives next to OpenStudio.exe:
#   <app>\sana_sprint_server.py   <app>\models\sana-sprint-0.6b   <app>\data\sana_sprint.log
APP_DIR = os.path.dirname(os.path.abspath(__file__))
MODEL_DIR = os.environ.get("OPENSTUDIO_SANA_MODEL") or os.path.join(APP_DIR, "models", "sana-sprint-0.6b")
LOG_PATH = os.environ.get("OPENSTUDIO_SANA_LOG") or os.path.join(APP_DIR, "data", "sana_sprint.log")
DEFAULT_STEPS = 2

_lock = threading.RLock()
_cond = threading.Condition(_lock)
_state = {
    "ready": False,
    "loading": True,
    "busy": False,
    "model": "sana-sprint-0.6b",
    "error": None,
    "load_secs": 0.0,
    "pending": None,
    "jobs": {},
}
_pipe = None
_has_step_cb = False


def log(msg):
    try:
        os.makedirs(os.path.dirname(LOG_PATH), exist_ok=True)
        with open(LOG_PATH, "a", encoding="utf-8") as f:
            f.write(f"[{time.strftime('%H:%M:%S')}] {msg}\n")
    except Exception:
        pass


def load_pipeline():
    global _pipe, _has_step_cb
    t0 = time.time()
    try:
        import torch
        from diffusers import SanaSprintPipeline

        log(f"loading {MODEL_DIR} (torch {torch.__version__}, cuda={torch.cuda.is_available()})")
        kwargs = dict(torch_dtype=torch.bfloat16, local_files_only=True)
        try:
            import accelerate  # noqa: F401
            kwargs["low_cpu_mem_usage"] = True
        except Exception:
            pass
        p = SanaSprintPipeline.from_pretrained(MODEL_DIR, **kwargs)
        # 8 GB card shared with ComfyUI: keep only the active sub-model on the GPU
        # (text encoder -> transformer -> VAE) and offload the rest to system RAM.
        offloaded = False
        try:
            p.enable_model_cpu_offload()
            offloaded = True
        except Exception as e:
            log(f"model_cpu_offload unavailable ({e}); moving whole pipeline to cuda")
            p.to("cuda")
        try:
            _has_step_cb = "callback_on_step_end" in inspect.signature(p.__call__).parameters
        except Exception:
            _has_step_cb = False
        _pipe = p
        with _cond:
            _state["ready"] = True
            _state["loading"] = False
            _state["load_secs"] = round(time.time() - t0, 2)
            _cond.notify_all()
        log(f"pipeline ready in {_state['load_secs']}s (cpu_offload={offloaded}, step_cb={_has_step_cb})")
    except Exception as e:
        with _cond:
            _state["loading"] = False
            _state["error"] = f"{type(e).__name__}: {e}"
            _cond.notify_all()
        log("LOAD ERROR\n" + traceback.format_exc())


def _worker():
    while True:
        with _cond:
            while _state["pending"] is None:
                _cond.wait()
            job = _state["pending"]
            _state["pending"] = None
            rec = _state["jobs"][job["id"]]
            rec.update(stage="loading model", prog=0.02, step=[0, job["steps"]], t0=time.time())
            _state["busy"] = True
        try:
            with _cond:
                while not _state["ready"] and _state["loading"] and not _state["error"]:
                    _cond.wait(0.5)
                if _state["error"]:
                    raise RuntimeError(_state["error"])

            import torch

            t0 = time.time()
            steps = int(job["steps"])
            width = int(job["width"])
            height = int(job["height"])
            log(f"job {job['id']} start {width}x{height} steps={steps} seed={job['seed']}")

            def on_step(p, i, t, cb_kwargs):
                try:
                    with _cond:
                        rec.update(
                            stage="sampling",
                            prog=0.10 + 0.80 * (i + 1) / max(steps, 1),
                            step=[i + 1, steps],
                            secs=round(time.time() - t0, 2),
                        )
                except Exception:
                    pass
                return cb_kwargs if isinstance(cb_kwargs, dict) else {}

            try:
                torch.cuda.empty_cache()
            except Exception:
                pass
            with _cond:
                rec.update(stage="sampling", prog=0.10, step=[0, steps], secs=round(time.time() - t0, 2))

            gen = torch.Generator(device="cpu").manual_seed(int(job["seed"]) & 0x7FFFFFFFFFFFFFFF)
            call_kwargs = dict(
                prompt=job["prompt"],
                height=height,
                width=width,
                num_inference_steps=steps,
                generator=gen,
            )
            if _has_step_cb:
                out = _pipe(callback_on_step_end=on_step, **call_kwargs)
            else:
                out = _pipe(**call_kwargs)

            with _cond:
                rec.update(stage="decoding image", prog=0.93, secs=round(time.time() - t0, 2))
            img = out.images[0]
            buf = io.BytesIO()
            img.save(buf, format="PNG")
            data = buf.getvalue()
            secs = round(time.time() - t0, 2)
            w, h = img.size
            with _cond:
                rec.update(
                    done=True,
                    stage="done",
                    prog=1.0,
                    image=data,
                    w=w,
                    h=h,
                    secs=secs,
                    step=[steps, steps],
                )
                _state["busy"] = False
            del out
            try:
                torch.cuda.empty_cache()
            except Exception:
                pass
            log(f"job {job['id']} done {w}x{h} in {secs}s")
        except Exception as e:
            import torch  # noqa: F401
            try:
                torch.cuda.empty_cache()
            except Exception:
                pass
            with _cond:
                rec2 = _state["jobs"].get(job["id"])
                if rec2 is not None:
                    rec2.update(done=True, error=f"{type(e).__name__}: {e}", secs=round(time.time() - rec2.get("t0", time.time()), 2))
                _state["busy"] = False
            log("JOB ERROR\n" + traceback.format_exc())
        finally:
            with _cond:
                _cond.notify_all()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def _send(self, code, body, ctype="application/json"):
        if isinstance(body, (dict, list)):
            body = json.dumps(body).encode("utf-8")
        elif isinstance(body, str):
            body = body.encode("utf-8")
        try:
            self.send_response(code)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except Exception:
            pass

    def _read_json(self):
        try:
            n = int(self.headers.get("Content-Length", "0") or "0")
            if n <= 0:
                return {}
            return json.loads(self.rfile.read(n).decode("utf-8"))
        except Exception:
            return {}

    def do_GET(self):
        u = urlparse(self.path)
        q = parse_qs(u.query)
        if u.path == "/health":
            with _cond:
                return self._send(200, {
                    "ok": True,
                    "model": _state["model"],
                    "ready": _state["ready"],
                    "loading": _state["loading"],
                    "busy": _state["busy"],
                    "error": _state["error"],
                    "load_secs": _state["load_secs"],
                    "pid": os.getpid(),
                })
        if u.path == "/status":
            jid = (q.get("id") or [""])[0]
            with _cond:
                rec = _state["jobs"].get(jid)
                if rec is None:
                    return self._send(404, {"ok": False, "error": "job not found"})
                return self._send(200, {
                    "ok": True,
                    "done": bool(rec.get("done", False)),
                    "stage": rec.get("stage", "starting"),
                    "prog": float(rec.get("prog", 0.0)),
                    "step": rec.get("step", [0, 0]),
                    "secs": float(rec.get("secs", 0.0)),
                    "w": int(rec.get("w", 0)),
                    "h": int(rec.get("h", 0)),
                    "error": rec.get("error"),
                })
        if u.path == "/image":
            jid = (q.get("id") or [""])[0]
            with _cond:
                rec = _state["jobs"].get(jid)
                data = rec.get("image") if rec else None
            if data:
                return self._send(200, data, "image/png")
            return self._send(404, {"ok": False, "error": "image not ready"})
        return self._send(404, {"ok": False, "error": "unknown endpoint"})

    def do_POST(self):
        u = urlparse(self.path)
        body = self._read_json()
        if u.path == "/generate":
            prompt = str(body.get("prompt", "")).strip()
            if not prompt:
                return self._send(400, {"ok": False, "error": "prompt is empty"})
            try:
                width = int(body.get("width", 1024))
                height = int(body.get("height", 1024))
                steps = int(body.get("steps", DEFAULT_STEPS))
                seed = int(body.get("seed", 0))
            except Exception:
                return self._send(400, {"ok": False, "error": "bad parameters"})
            width = max(256, min(2048, (width // 32) * 32))
            height = max(256, min(2048, (height // 32) * 32))
            steps = max(1, min(4, steps))
            jid = uuid.uuid4().hex[:16]
            with _cond:
                if _state["pending"] is not None:
                    return self._send(409, {"ok": False, "busy": True, "error": "worker is busy"})
                _state["jobs"][jid] = {"done": False, "stage": "queued", "prog": 0.0, "step": [0, steps]}
                # keep the job table small
                if len(_state["jobs"]) > 12:
                    for old in list(_state["jobs"].keys())[:-10]:
                        if old != jid:
                            _state["jobs"].pop(old, None)
                _state["pending"] = {"id": jid, "prompt": prompt, "width": width, "height": height, "steps": steps, "seed": seed}
                _cond.notify_all()
            return self._send(200, {"ok": True, "job": jid, "width": width, "height": height, "steps": steps})
        if u.path == "/shutdown":
            self._send(200, {"ok": True})
            log("shutdown requested")
            def _die():
                time.sleep(0.25)
                os._exit(0)
            threading.Thread(target=_die, daemon=True).start()
            return
        return self._send(404, {"ok": False, "error": "unknown endpoint"})


class Server(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True


def main():
    log(f"starting sana-sprint worker pid={os.getpid()} py={sys.version.split()[0]}")
    threading.Thread(target=load_pipeline, daemon=True).start()
    threading.Thread(target=_worker, daemon=True).start()
    srv = Server((HOST, PORT), Handler)
    log(f"listening on http://{HOST}:{PORT}")
    srv.serve_forever()


if __name__ == "__main__":
    main()
