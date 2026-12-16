# Диктовка в реальном времени для My Agents.
#
# Постоянный процесс: модель (Parakeet v3, русский + английский, с пунктуацией) загружается один раз,
# потом по командам из stdin пишет микрофон и по ходу речи присылает текст.
#
# stdin (по строке): start | stop | cancel | quit
# stdout (JSON по строке): {"ready":true} | {"partial":"..."} | {"final":"..."} | {"error":"..."}
import glob
import json
import os
import queue
import signal
import subprocess
import sys
import threading
import time
import urllib.request

import numpy as np

RATE = 16000
TICK = 0.05          # шаг основного цикла
DECODE_EVERY = 0.45  # как часто пересчитываем текст, пока говорят
MIN_NEW = 0.30       # минимум нового звука для пересчёта
SILENCE_COMMIT = 0.7 # пауза, после которой фраза считается законченной
MAX_WINDOW = 18.0    # окно не растёт дольше (скорость распознавания ~0.1 с на секунду звука)
HF_REPO = "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
FILES = ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"]


def out(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def model_dir():
    """Модель из кэша HuggingFace, иначе скачиваем один раз в папку данных."""
    for d in glob.glob(os.path.expanduser("~/.cache/huggingface/hub/models--csukuangfj--sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/snapshots/*/")):
        if all(os.path.exists(os.path.join(d, f)) for f in FILES):
            return d
    d = os.environ.get("MY_AGENTS_STT_DIR") or os.path.expanduser("~/.local/share/my-agents/stt-model")
    os.makedirs(d, exist_ok=True)
    for f in FILES:
        path = os.path.join(d, f)
        if os.path.exists(path):
            continue
        tmp = path + ".part"
        url = f"https://huggingface.co/{HF_REPO}/resolve/main/{f}"
        urllib.request.urlretrieve(url, tmp)
        os.replace(tmp, path)
    return d


def load():
    import sherpa_onnx

    d = model_dir()
    threads = max(2, min(8, (os.cpu_count() or 4) // 2))
    rec = sherpa_onnx.OfflineRecognizer.from_transducer(
        encoder=os.path.join(d, "encoder.int8.onnx"),
        decoder=os.path.join(d, "decoder.int8.onnx"),
        joiner=os.path.join(d, "joiner.int8.onnx"),
        tokens=os.path.join(d, "tokens.txt"),
        num_threads=threads,
        sample_rate=RATE,
        feature_dim=128,
        model_type="nemo_transducer",
    )
    # Прогрев: первый вызов всегда медленнее.
    s = rec.create_stream()
    s.accept_waveform(RATE, np.zeros(RATE, dtype=np.float32))
    rec.decode_stream(s)
    return rec


def decode(rec, audio):
    if len(audio) < RATE * 0.25:
        return ""
    s = rec.create_stream()
    s.accept_waveform(RATE, audio)
    rec.decode_stream(s)
    return s.result.text.strip()


class Recorder:
    """Микрофон через pw-record: сырые 16-битные отсчёты в stdout."""

    def __init__(self):
        self.buf = bytearray()
        self.lock = threading.Lock()
        self.proc = None
        fake = os.environ.get("MY_AGENTS_STT_FAKE_WAV")
        if fake:  # тест без микрофона: файл «звучит» в реальном времени
            import soundfile as sf

            data, rate = sf.read(fake, dtype="int16")
            if data.ndim > 1:
                data = data[:, 0]
            if rate != RATE:
                idx = np.linspace(0, len(data) - 1, int(len(data) * RATE / rate)).astype("int64")
                data = data[idx]
            pcm = np.concatenate([data, np.zeros(RATE, dtype=np.int16)]).tobytes()
            self.stopped = False

            def feed():
                step = 3200
                for i in range(0, len(pcm), step):
                    if self.stopped:
                        return
                    with self.lock:
                        self.buf += pcm[i:i + step]
                    time.sleep(step / 2 / RATE)

            threading.Thread(target=feed, daemon=True).start()
            return
        for cmd in (
            ["pw-record", "--raw", "--rate", str(RATE), "--channels", "1", "--format", "s16", "--latency", "20ms", "-"],
            ["parecord", "--raw", f"--rate={RATE}", "--channels=1", "--format=s16le", "--latency-msec=20"],
        ):
            try:
                self.proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL, bufsize=0)
                break
            except OSError:
                continue
        if self.proc is None:
            raise RuntimeError("не удалось включить микрофон (нужен pw-record или parecord)")
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self):
        while True:
            chunk = self.proc.stdout.read(3200)
            if not chunk:
                break
            with self.lock:
                self.buf += chunk

    def audio(self):
        with self.lock:
            n = len(self.buf) // 2 * 2
            data = bytes(self.buf[:n])
        return np.frombuffer(data, dtype=np.int16).astype(np.float32) / 32768.0

    def stop(self):
        if self.proc is None:
            self.stopped = True
            return
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGINT)
            try:
                self.proc.wait(timeout=1.0)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        time.sleep(0.05)


def frame_rms(a):
    n = (len(a) // 480) * 480
    if n == 0:
        return np.zeros(0, dtype=np.float32)
    return np.sqrt((a[:n].reshape(-1, 480) ** 2).mean(axis=1))


class Session:
    def __init__(self, rec):
        self.rec = rec
        self.mic = Recorder()
        self.committed = ""      # законченные фразы
        self.seg_start = 0       # начало текущей фразы (в отсчётах)
        self.last_decode = 0.0
        self.last_len = 0
        self.last_partial = None

    def _threshold(self, audio):
        r = frame_rms(audio)
        if len(r) < 10:
            return 0.01
        floor = float(np.percentile(r, 10))
        return max(0.006, min(0.05, floor * 3.0))

    @staticmethod
    def _join(a, b):
        return (a + " " + b).strip() if a and b else (a or b)

    def tick(self):
        audio = self.mic.audio()
        n = len(audio)
        now = time.time()
        if n - self.last_len < MIN_NEW * RATE or now - self.last_decode < DECODE_EVERY:
            return
        self.last_decode = now
        self.last_len = n
        win = audio[self.seg_start:]
        thr = self._threshold(audio)
        r = frame_rms(win)
        speech = len(r) > 0 and float(r.max()) > thr
        text = decode(self.rec, win) if speech else ""
        # Пауза в конце: фраза закончена, фиксируем и начинаем следующую с чистого окна.
        tail_frames = int(SILENCE_COMMIT / 0.03)
        silent_tail = len(r) > tail_frames and float(r[-tail_frames:].max()) < thr
        too_long = len(win) > MAX_WINDOW * RATE
        if (silent_tail and speech) or too_long:
            self.committed = self._join(self.committed, text)
            self.seg_start = n
            text = ""
        partial = self._join(self.committed, text)
        if partial != self.last_partial:
            self.last_partial = partial
            out({"partial": partial})

    def finish(self):
        self.mic.stop()
        audio = self.mic.audio()
        win = audio[self.seg_start:]
        thr = self._threshold(audio)
        r = frame_rms(win)
        text = decode(self.rec, win) if len(r) and float(r.max()) > thr else ""
        return self._join(self.committed, text)

    def cancel(self):
        self.mic.stop()


def main():
    try:
        rec = load()
    except Exception as e:  # noqa: BLE001
        out({"error": f"не удалось загрузить модель распознавания: {e}"})
        return 1
    out({"ready": True})

    cmds = queue.Queue()

    def read_stdin():
        for line in sys.stdin:
            cmds.put(line.strip())
        cmds.put("quit")

    threading.Thread(target=read_stdin, daemon=True).start()

    sess = None
    while True:
        try:
            cmd = cmds.get(timeout=TICK)
        except queue.Empty:
            cmd = None
        try:
            if cmd == "quit":
                if sess:
                    sess.cancel()
                return 0
            if cmd == "start" and sess is None:
                sess = Session(rec)
            elif cmd == "stop" and sess is not None:
                text = sess.finish()
                sess = None
                out({"final": text})
            elif cmd == "cancel" and sess is not None:
                sess.cancel()
                sess = None
                out({"final": None})
            elif sess is not None:
                sess.tick()
        except Exception as e:  # noqa: BLE001
            if sess is not None:
                try:
                    sess.cancel()
                except Exception:  # noqa: BLE001
                    pass
            sess = None
            out({"error": str(e)})


if __name__ == "__main__":
    sys.exit(main())
