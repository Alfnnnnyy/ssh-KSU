import {
  Adb,
  AdbDaemonTransport,
  AdbPacket,
  AdbPacketSerializeStream,
} from '@yume-chan/adb';
import {
  AdbScrcpyClient,
  AdbScrcpyOptions3_1,
} from '@yume-chan/adb-scrcpy';
import AdbWebCredentialStore from '@yume-chan/adb-credential-web';
import {
  AndroidKeyCode,
  AndroidKeyEventAction,
  AndroidMotionEventAction,
  AndroidMotionEventButton,
  ScrcpyPointerId,
} from '@yume-chan/scrcpy';
import {
  BitmapVideoFrameRenderer,
  WebCodecsVideoDecoder,
  WebGLVideoFrameRenderer,
} from '@yume-chan/scrcpy-decoder-webcodecs';
import {
  Consumable,
  ReadableStream,
  StructDeserializeStream,
  pipeFrom,
} from '@yume-chan/stream-extra';

export interface RemoteSession {
  client: AdbScrcpyClient<AdbScrcpyOptions3_1<boolean>>;
  decoder: WebCodecsVideoDecoder;
  rendererElement: HTMLCanvasElement;
  videoSize: () => { width: number; height: number };
  disconnect: () => void;
  sendTouch: (action: 'down' | 'move' | 'up', x: number, y: number) => Promise<void>;
  sendKey: (key: 'back' | 'home' | 'power' | 'recents') => Promise<void>;
}

export function mapClientPointToVideo(
  clientX: number,
  clientY: number,
  rect: { left: number; top: number; width: number; height: number },
  videoWidth: number,
  videoHeight: number
): { x: number; y: number } | null {
  if (rect.width <= 0 || rect.height <= 0 || videoWidth <= 0 || videoHeight <= 0) {
    return null;
  }
  const scale = Math.min(rect.width / videoWidth, rect.height / videoHeight);
  const paintedWidth = videoWidth * scale;
  const paintedHeight = videoHeight * scale;
  const offsetX = (rect.width - paintedWidth) / 2;
  const offsetY = (rect.height - paintedHeight) / 2;

  const relX = Math.min(Math.max(clientX - rect.left - offsetX, 0), paintedWidth);
  const relY = Math.min(Math.max(clientY - rect.top - offsetY, 0), paintedHeight);

  return {
    x: (relX / paintedWidth) * videoWidth,
    y: (relY / paintedHeight) * videoHeight,
  };
}

function createAdbConnectionFromWs(ws: WebSocket) {
  const rawReadable = new ReadableStream<Uint8Array>({
    start(controller) {
      ws.binaryType = 'arraybuffer';
      ws.onmessage = (event) => {
        if (event.data instanceof ArrayBuffer) {
          controller.enqueue(new Uint8Array(event.data));
        }
      };
      ws.onclose = () => {
        try {
          controller.close();
        } catch {
          // ignore
        }
      };
      ws.onerror = (e) => {
        try {
          controller.error(e);
        } catch {
          // ignore
        }
      };
    },
    cancel() {
      ws.close();
    },
  });

  const readable = rawReadable.pipeThrough(new StructDeserializeStream(AdbPacket));
  const writable = pipeFrom(
    new Consumable.WritableStream<Uint8Array>({
      write(chunk) {
        if (ws.readyState === WebSocket.OPEN) {
          ws.send(chunk);
        }
      },
    }),
    new AdbPacketSerializeStream()
  );
  return { readable, writable };
}

export async function connectRemoteScreen(
  targetAddress: string,
  wsproxy: { port: number; token: string },
  onStatus: (msg: string) => void,
  onVideoSize?: (width: number, height: number) => void,
  onDisconnected?: () => void
): Promise<RemoteSession> {
  const target = targetAddress.includes(':') ? targetAddress : `${targetAddress}:5555`;
  onStatus(`Menghubungkan ke ${target}...`);

  const wsUrl = `ws://127.0.0.1:${wsproxy.port}/adb?target=${encodeURIComponent(target)}&token=${encodeURIComponent(wsproxy.token)}`;
  const ws = new WebSocket(wsUrl);

  let adb: Adb | null = null;
  let client: AdbScrcpyClient<AdbScrcpyOptions3_1<boolean>> | null = null;
  let decoder: WebCodecsVideoDecoder | null = null;
  let closed = false;

  const cleanup = () => {
    if (closed) return;
    closed = true;
    try {
      decoder?.dispose();
    } catch {}
    try {
      void client?.close();
    } catch {}
    try {
      void adb?.close();
    } catch {}
    try {
      ws.close();
    } catch {}
  };

  await new Promise<void>((resolve, reject) => {
    ws.onopen = () => resolve();
    ws.onerror = () => reject(new Error(`Gagal membuka koneksi ke ${target} (periksa apakah Wireless ADB menyala).`));
  });

  try {
    onStatus('Koneksi terbuka. Mengautentikasi ADB...');
    const credentialStore = new AdbWebCredentialStore('RemoteSH');
    const connection = createAdbConnectionFromWs(ws);

    const transport = await AdbDaemonTransport.authenticate({
      serial: target,
      connection,
      credentialStore,
    });

    adb = new Adb(transport);
    onStatus('ADB terhubung. Menyiapkan scrcpy-server...');

    // Fetch pre-bundled scrcpy-server binary
    const serverRes = await fetch('./scrcpy-server');
    if (!serverRes.ok) {
      throw new Error('File scrcpy-server tidak ditemukan di webroot.');
    }
    const serverBytes = await serverRes.arrayBuffer();

    const sync = await adb.sync();
    try {
      const stream = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new Uint8Array(serverBytes));
          controller.close();
        },
      });
      await sync.write({
        filename: '/data/local/tmp/scrcpy-server.jar',
        file: stream,
      });
    } finally {
      await sync.dispose();
    }

    onStatus('Menjalankan scrcpy di perangkat target...');
    const options = new AdbScrcpyOptions3_1({
      tunnelForward: true,
      maxSize: 1280,
      videoBitRate: 4_000_000,
      maxFps: 60,
      audio: false,
    });

    client = await AdbScrcpyClient.start(
      adb,
      '/data/local/tmp/scrcpy-server.jar',
      options
    );

    if (!client.videoStream) {
      throw new Error('Perangkat tidak mengirim video stream.');
    }

    const { metadata, stream: videoStream } = await client.videoStream;
    onStatus(`Menerima video (${metadata.codec})...`);

    let canvas: HTMLCanvasElement;
    let renderer: WebGLVideoFrameRenderer | BitmapVideoFrameRenderer;

    if (WebGLVideoFrameRenderer.isSupported) {
      const r = new WebGLVideoFrameRenderer();
      renderer = r;
      canvas = r.canvas as HTMLCanvasElement;
    } else {
      const r = new BitmapVideoFrameRenderer();
      renderer = r;
      canvas = r.canvas as HTMLCanvasElement;
    }

    decoder = new WebCodecsVideoDecoder({
      codec: metadata.codec,
      renderer,
    });

    void videoStream.pipeTo(decoder.writable).catch(() => {});

    let screenWidth = 1080;
    let screenHeight = 2400;

    decoder.sizeChanged(({ width, height }) => {
      screenWidth = width;
      screenHeight = height;
      canvas.width = width;
      canvas.height = height;
      onVideoSize?.(width, height);
    });

    ws.addEventListener('close', () => {
      const wasClosed = closed;
      cleanup();
      if (!wasClosed) {
        onDisconnected?.();
      }
    });

    onStatus('Layar terhubung.');

    const controller = client.controller;

    return {
      client,
      decoder,
      rendererElement: canvas,
      videoSize: () => ({ width: screenWidth, height: screenHeight }),
      disconnect: cleanup,
    async sendTouch(action, x, y) {
      if (!controller) return;
      const motionAction =
        action === 'down'
          ? AndroidMotionEventAction.Down
          : action === 'move'
            ? AndroidMotionEventAction.Move
            : AndroidMotionEventAction.Up;

      const px = Math.min(Math.max(0, Math.round(x)), screenWidth);
      const py = Math.min(Math.max(0, Math.round(y)), screenHeight);
      const isUp = action === 'up';

      await controller.injectTouch({
        action: motionAction,
        pointerId: ScrcpyPointerId.Finger,
        pointerX: px,
        pointerY: py,
        videoWidth: screenWidth,
        videoHeight: screenHeight,
        pressure: isUp ? 0 : 1,
        actionButton: action === 'down' ? AndroidMotionEventButton.Primary : 0,
        buttons: isUp ? 0 : AndroidMotionEventButton.Primary,
      });
    },
    async sendKey(key) {
      if (!controller) return;
      if (key === 'back') {
        await controller.backOrScreenOn(AndroidKeyEventAction.Down);
        await controller.backOrScreenOn(AndroidKeyEventAction.Up);
      } else if (key === 'home') {
        await controller.injectKeyCode({
          action: AndroidKeyEventAction.Down,
          keyCode: AndroidKeyCode.AndroidHome,
          metaState: 0,
          repeat: 0,
        });
        await controller.injectKeyCode({
          action: AndroidKeyEventAction.Up,
          keyCode: AndroidKeyCode.AndroidHome,
          metaState: 0,
          repeat: 0,
        });
      } else if (key === 'power') {
        await controller.injectKeyCode({
          action: AndroidKeyEventAction.Down,
          keyCode: AndroidKeyCode.Power,
          metaState: 0,
          repeat: 0,
        });
        await controller.injectKeyCode({
          action: AndroidKeyEventAction.Up,
          keyCode: AndroidKeyCode.Power,
          metaState: 0,
          repeat: 0,
        });
      } else if (key === 'recents') {
        await controller.injectKeyCode({
          action: AndroidKeyEventAction.Down,
          keyCode: AndroidKeyCode.AndroidAppSwitch,
          metaState: 0,
          repeat: 0,
        });
        await controller.injectKeyCode({
          action: AndroidKeyEventAction.Up,
          keyCode: AndroidKeyCode.AndroidAppSwitch,
          metaState: 0,
          repeat: 0,
        });
      }
    },
  };
  } catch (err) {
    cleanup();
    throw err;
  }
}
