const MAX_RETRY_MS = 8000;

export function createSocket({ onEvent, onAudio, onOpen, onClose }) {
  let socket = null;
  let retry = 0;
  let timer = 0;
  let stopped = false;

  function url() {
    const scheme = window.location.protocol === "https:" ? "wss" : "ws";
    return `${scheme}://${window.location.host}/ws`;
  }

  function connect() {
    if (stopped) return;
    clearTimeout(timer);
    try {
      socket = new WebSocket(url());
    } catch {
      schedule();
      return;
    }
    socket.binaryType = "arraybuffer";
    socket.addEventListener("open", () => {
      retry = 0;
      onOpen?.();
    });
    socket.addEventListener("message", (event) => {
      if (typeof event.data === "string") {
        let payload;
        try {
          payload = JSON.parse(event.data);
        } catch {
          return;
        }
        onEvent?.(payload);
        return;
      }
      if (event.data instanceof ArrayBuffer) onAudio?.(event.data);
    });
    socket.addEventListener("close", () => {
      socket = null;
      onClose?.();
      schedule();
    });
    socket.addEventListener("error", () => {
      socket?.close();
    });
  }

  function schedule() {
    if (stopped) return;
    const delay = Math.min(MAX_RETRY_MS, 500 * 2 ** retry);
    retry += 1;
    clearTimeout(timer);
    timer = window.setTimeout(connect, delay);
  }

  function send(payload) {
    if (!socket || socket.readyState !== WebSocket.OPEN) return false;
    socket.send(JSON.stringify(payload));
    return true;
  }

  function sendBytes(buffer) {
    if (!socket || socket.readyState !== WebSocket.OPEN) return false;
    if (socket.bufferedAmount > 512 * 1024) return false;
    socket.send(buffer);
    return true;
  }

  function isOpen() {
    return Boolean(socket) && socket.readyState === WebSocket.OPEN;
  }

  function close() {
    stopped = true;
    clearTimeout(timer);
    socket?.close();
    socket = null;
  }

  return { connect, send, sendBytes, isOpen, close };
}
