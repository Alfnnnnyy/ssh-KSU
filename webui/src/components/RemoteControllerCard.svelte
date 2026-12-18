<script lang="ts">
  import { onDestroy } from 'svelte';
  import { remoteshApi } from '../lib/api';
  import {
    connectRemoteScreen,
    mapClientPointToVideo,
    type RemoteSession,
  } from '../lib/scrcpyRemote';

  interface Props {
    busy: boolean;
  }

  let { busy }: Props = $props();

  let targetIp = $state('');
  let connecting = $state(false);
  let statusText = $state('');
  let errorText = $state('');
  let activeSession = $state<RemoteSession | null>(null);
  let screenContainer: HTMLDivElement | null = $state(null);
  let videoWidth = $state(1080);
  let videoHeight = $state(2400);
  let activePointerId: number | null = null;

  onDestroy(() => {
    activeSession?.disconnect();
    activeSession = null;
  });

  async function handleConnect() {
    let raw = targetIp.trim();
    const match = raw.match(/(\b(?:\d{1,3}\.){3}\d{1,3}(?::\d+)?\b)/);
    if (match) {
      raw = match[1];
      targetIp = raw;
    }
    if (!raw) {
      errorText = 'Masukkan IP target (contoh: 100.x.y.z:5555 atau 127.0.0.1:5555).';
      statusText = '';
      return;
    }

    connecting = true;
    errorText = '';
    statusText = 'Menyiapkan wsproxy...';

    try {
      if (activeSession) {
        activeSession.disconnect();
        activeSession = null;
      }

      const wsproxy = await remoteshApi.ensureWsproxy(2246);
      const session = await connectRemoteScreen(
        raw,
        wsproxy,
        (msg) => {
          statusText = msg;
        },
        (w, h) => {
          videoWidth = w;
          videoHeight = h;
        },
        () => {
          activeSession = null;
          activePointerId = null;
          if (screenContainer) {
            screenContainer.innerHTML = '';
          }
          statusText = 'Koneksi terputus.';
        }
      );

      activeSession = session;
      const size = session.videoSize();
      videoWidth = size.width;
      videoHeight = size.height;

      if (screenContainer) {
        screenContainer.innerHTML = '';
        const canvas = session.rendererElement;
        canvas.style.width = '100%';
        canvas.style.height = '100%';
        canvas.style.objectFit = 'contain';
        canvas.style.display = 'block';
        screenContainer.appendChild(canvas);
      }
    } catch (err) {
      errorText = err instanceof Error ? err.message : String(err);
      statusText = '';
      if (activeSession) {
        activeSession.disconnect();
        activeSession = null;
      }
    } finally {
      connecting = false;
    }
  }

  function handleDisconnect() {
    if (activeSession) {
      activeSession.disconnect();
      activeSession = null;
    }
    activePointerId = null;
    if (screenContainer) {
      screenContainer.innerHTML = '';
    }
    errorText = '';
    statusText = 'Koneksi diputus.';
  }

  function handlePointer(e: PointerEvent, action: 'down' | 'move' | 'up') {
    if (!activeSession) return;
    e.preventDefault();
    e.stopPropagation();

    if (action === 'down') {
      if (activePointerId !== null && activePointerId !== e.pointerId) return;
      activePointerId = e.pointerId;
      try {
        (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
      } catch {}
    } else {
      if (activePointerId !== e.pointerId) return;
      if (action === 'move' && e.buttons === 0) return;
      if (action === 'up') {
        activePointerId = null;
      }
    }

    const canvas = activeSession.rendererElement;
    const rect = canvas.getBoundingClientRect();
    const size = activeSession.videoSize();
    const mapped = mapClientPointToVideo(
      e.clientX,
      e.clientY,
      rect,
      size.width,
      size.height
    );
    if (!mapped) return;

    void activeSession.sendTouch(action, mapped.x, mapped.y);
  }
</script>

<section class="rounded-xl border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-col gap-3">
  <div class="flex items-center justify-between gap-2">
    <div>
      <h2 class="m-0 text-xs font-semibold uppercase tracking-wide text-[var(--muted)]">Kontrol Layar HP Lain (Remote Screen)</h2>
      <p class="m-0 mt-0.5 text-xs text-[var(--muted)]">Lihat dan sentuh layar HP target langsung di WebUI ini</p>
    </div>
    <span
      class="rounded border px-2 py-0.5 text-xs font-bold font-mono whitespace-nowrap"
      style:border-color={activeSession ? 'var(--ok-bg)' : connecting ? 'var(--warn)' : 'var(--border-strong)'}
      style:background-color={activeSession ? 'var(--ok-bg)' : 'var(--bg)'}
      style:color={activeSession ? '#ffffff' : connecting ? 'var(--warn)' : 'var(--muted)'}
    >
      {activeSession ? 'TERHUBUNG' : connecting ? 'MENGHUBUNGKAN' : 'STANDBY'}
    </span>
  </div>

  <div class="flex flex-col gap-2">
    <div class="flex items-center justify-between gap-2">
      <label for="remote-target-ip" class="text-xs font-semibold text-[var(--muted)]">
        Alamat IP:Port HP Target
      </label>
      {#if !activeSession}
        <button
          type="button"
          disabled={connecting}
          onclick={() => {
            targetIp = '127.0.0.1:5555';
            void handleConnect();
          }}
          class="min-h-11 rounded-lg px-2 text-xs font-semibold text-[var(--accent-text)] underline disabled:opacity-50"
        >
          Tes Layar HP Ini
        </button>
      {/if}
    </div>
    <div class="flex items-center gap-2">
      <input
        id="remote-target-ip"
        type="text"
        bind:value={targetIp}
        disabled={connecting || activeSession !== null}
        placeholder="100.80.20.10:5555 atau 127.0.0.1:5555"
        class="min-h-11 w-full rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-3 font-mono text-[13px] text-[var(--fg)] disabled:opacity-60"
      />
      {#if !activeSession}
        <button
          type="button"
          disabled={busy || connecting || !targetIp.trim()}
          onclick={handleConnect}
          class="min-h-11 shrink-0 rounded-lg bg-[var(--accent)] px-3.5 text-sm font-semibold text-[var(--accent-fg)] disabled:opacity-50"
        >
          {connecting ? 'Konek...' : 'Konek Layar'}
        </button>
      {:else}
        <button
          type="button"
          onclick={handleDisconnect}
          class="min-h-11 shrink-0 rounded-lg bg-[var(--err-bg)] px-3.5 text-sm font-semibold text-white"
        >
          Putus
        </button>
      {/if}
    </div>
  </div>

  {#if errorText}
    <p role="alert" class="m-0 rounded-lg border border-[var(--err)] bg-[var(--bg)] px-3 py-2 text-xs text-[var(--err)]">
      {errorText}
    </p>
  {:else if statusText}
    <p class="m-0 text-xs text-[var(--muted)]">{statusText}</p>
  {/if}

  <div
    role="region"
    aria-label="Layar HP Target"
    class="relative mx-auto w-full max-w-[420px] max-h-[68dvh] rounded-xl border border-[var(--border-strong)] bg-black overflow-hidden flex flex-col justify-center items-center touch-none select-none"
    style:aspect-ratio={`${videoWidth} / ${videoHeight}`}
    onpointerdown={(e) => handlePointer(e, 'down')}
    onpointermove={(e) => handlePointer(e, 'move')}
    onpointerup={(e) => handlePointer(e, 'up')}
    onpointercancel={(e) => handlePointer(e, 'up')}
  >
    <div bind:this={screenContainer} class="w-full h-full flex items-center justify-center pointer-events-none"></div>

    {#if !activeSession && !connecting}
      <div class="absolute inset-0 flex flex-col items-center justify-center p-4 text-center pointer-events-none">
        <span class="text-xs font-mono text-[var(--muted)]">
          Layar HP target akan tampil di sini setelah tersambung.
        </span>
      </div>
    {:else if connecting && !activeSession}
      <div class="absolute inset-0 flex flex-col items-center justify-center p-4 text-center pointer-events-none">
        <span class="text-xs font-mono text-white">Menyiapkan stream video...</span>
      </div>
    {/if}
  </div>

  {#if activeSession}
    <div class="grid grid-cols-4 gap-2 border-t border-[var(--border)] pt-3">
      <button
        type="button"
        onclick={() => activeSession?.sendKey('back')}
        class="min-h-11 rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-2 text-xs font-semibold text-[var(--fg)]"
      >
        Back
      </button>
      <button
        type="button"
        onclick={() => activeSession?.sendKey('home')}
        class="min-h-11 rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-2 text-xs font-semibold text-[var(--fg)]"
      >
        Home
      </button>
      <button
        type="button"
        onclick={() => activeSession?.sendKey('recents')}
        class="min-h-11 rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-2 text-xs font-semibold text-[var(--fg)]"
      >
        Recent
      </button>
      <button
        type="button"
        onclick={() => activeSession?.sendKey('power')}
        class="min-h-11 rounded-lg border border-[var(--err)] bg-[var(--bg)] px-2 text-xs font-semibold text-[var(--err)]"
      >
        Power
      </button>
    </div>
  {/if}
</section>
