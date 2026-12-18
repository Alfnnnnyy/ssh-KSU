<script lang="ts">
  import { onMount } from 'svelte';
  import { remoteshApi } from './lib/api';
  import { derivePbkdf2Spec, generateStrongPassword } from './lib/crypto';
  import type {
    CheckResult,
    ClaimStartResult,
    ConfigUpdate,
    KeyEntry,
    ModuleStatus,
  } from './lib/types';
  import ConnectionCard from './components/ConnectionCard.svelte';
  import ScrcpyCard from './components/ScrcpyCard.svelte';
  import RemoteControllerCard from './components/RemoteControllerCard.svelte';
  import TunnelCard from './components/TunnelCard.svelte';

  type TabId = 'ssh' | 'screen' | 'settings';

  const TABS: { id: TabId; label: string }[] = [
    { id: 'ssh', label: 'SSH' },
    { id: 'screen', label: 'Layar' },
    { id: 'settings', label: 'Setelan' },
  ];

  let activeTab = $state<TabId>('ssh');
  let status = $state<ModuleStatus | null>(null);
  let loadingInitial = $state(true);
  let loadError = $state('');
  let busy = $state(false);
  let checking = $state(false);
  let checkResult = $state<CheckResult | null>(null);
  let restartNeeded = $state(false);
  let sessionPw = $state('');
  let keys = $state<KeyEntry[]>([]);
  let newKey = $state('');
  let claim = $state<ClaimStartResult | null>(null);
  let logText = $state('');
  let activeLogWhich = $state<'ssh' | 'playit' | 'wsproxy' | null>(null);
  let loadingLog = $state(false);
  let toastMsg = $state('');
  let toastTimer: ReturnType<typeof setTimeout> | null = null;

  let draft = $state<ConfigUpdate>({
    localPort: 2222,
    maxLogKb: 256,
    publicAddr: '',
    enablePlayit: true,
    listenLan: false,
    autostart: false,
    passwordAuth: true,
    pubkeyAuth: true,
    logEnabled: true,
    susfsHide: true,
  });

  function showToast(msg: string) {
    toastMsg = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastMsg = '';
    }, 2600);
  }

  function syncDraft(s: ModuleStatus) {
    draft = {
      localPort: s.localPort,
      maxLogKb: s.maxLogKb,
      publicAddr: s.publicAddr,
      enablePlayit: s.enablePlayit,
      listenLan: s.listenLan,
      autostart: s.autostart,
      passwordAuth: s.passwordAuth,
      pubkeyAuth: s.pubkeyAuth,
      logEnabled: s.logEnabled,
      susfsHide: s.susfsHide,
    };
  }

  async function runAutoCheck(s: ModuleStatus) {
    if (!s.sshRunning) {
      checkResult = null;
      return;
    }
    checking = true;
    try {
      checkResult = await remoteshApi.check();
    } catch {
      checkResult = null;
    } finally {
      checking = false;
    }
  }

  async function refreshAll() {
    loadError = '';
    if (!status) loadingInitial = true;
    try {
      const s = await remoteshApi.status();
      status = s;
      syncDraft(s);
      const [loadedKeys, savedPw] = await Promise.all([
        remoteshApi.listKeys(),
        s.hasPassword ? remoteshApi.getPassword().catch(() => '') : Promise.resolve(''),
      ]);
      keys = loadedKeys;
      if (savedPw) sessionPw = savedPw;
      await runAutoCheck(s);
    } catch (err) {
      loadError = err instanceof Error ? err.message : String(err);
    } finally {
      loadingInitial = false;
    }
  }

  async function toggleSsh() {
    if (!status) return;
    const starting = !status.sshRunning;
    if (starting && !status.hasPassword && status.keyCount === 0) {
      showToast('Buat password atau tambah SSH key dulu');
      return;
    }
    busy = true;
    try {
      const next = starting ? await remoteshApi.start() : await remoteshApi.stop();
      status = next;
      syncDraft(next);
      restartNeeded = false;
      showToast(starting ? 'SSH dijalankan' : 'SSH dimatikan');
      await runAutoCheck(next);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function restartSsh() {
    busy = true;
    try {
      const next = await remoteshApi.restart();
      status = next;
      syncDraft(next);
      restartNeeded = false;
      showToast('SSH dimulai ulang');
      await runAutoCheck(next);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function saveConfig() {
    busy = true;
    try {
      const wasRunning = status?.sshRunning ?? false;
      await remoteshApi.saveConfig({ ...draft });
      if (wasRunning) {
        restartNeeded = true;
      }
      showToast('Pengaturan disimpan');
      await refreshAll();
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function setPassword(pw: string): Promise<boolean> {
    if (pw.length < 8) {
      showToast('Password minimal 8 karakter (disarankan 12+)');
      return false;
    }
    busy = true;
    try {
      const spec = await derivePbkdf2Spec(pw);
      await remoteshApi.setPasswordHash(spec, pw);
      sessionPw = pw;
      showToast(pw.length < 12 ? 'Password tersimpan (peringatan: < 12 char)' : 'Password tersimpan');
      await refreshAll();
      return true;
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
      return false;
    } finally {
      busy = false;
    }
  }

  async function addKey() {
    const k = newKey.trim();
    if (!k) return;
    busy = true;
    try {
      await remoteshApi.addKey(k);
      newKey = '';
      showToast('SSH key ditambahkan');
      await refreshAll();
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function deleteKey(index: string) {
    busy = true;
    try {
      await remoteshApi.deleteKey(index);
      showToast('SSH key dihapus');
      await refreshAll();
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function claimStart() {
    busy = true;
    try {
      claim = await remoteshApi.claimStart();
      showToast('Link claim siap, buka di browser');
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function claimFinish() {
    if (!claim) return;
    busy = true;
    try {
      await remoteshApi.claimExchange(claim.code);
      claim = null;
      showToast('playit.gg berhasil terhubung');
      await refreshAll();
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function setPlayitSecret(secret: string): Promise<boolean> {
    busy = true;
    try {
      await remoteshApi.setPlayitSecret(secret);
      showToast('Secret playit.gg tersimpan');
      await refreshAll();
      return true;
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
      return false;
    } finally {
      busy = false;
    }
  }

  async function clearPlayitSecret() {
    busy = true;
    try {
      await remoteshApi.clearPlayitSecret();
      showToast('Akun playit.gg diputuskan');
      await refreshAll();
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function loadLog(which: 'ssh' | 'playit' | 'wsproxy') {
    loadingLog = true;
    activeLogWhich = which;
    try {
      logText = (await remoteshApi.readLog(which)) || '(log kosong)';
    } catch (err) {
      logText = `Gagal membaca log: ${err instanceof Error ? err.message : String(err)}`;
    } finally {
      loadingLog = false;
    }
  }

  async function clearLogs() {
    busy = true;
    try {
      await remoteshApi.clearLogs();
      logText = '(log kosong)';
      showToast('Log dibersihkan');
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function copyText(value: string, label: string) {
    try {
      await navigator.clipboard.writeText(value);
      showToast(`${label} disalin`);
    } catch {
      showToast('Gagal menyalin');
    }
  }

  async function toggleAdb() {
    if (!status) return;
    busy = true;
    try {
      if (status.adbRunning) {
        await remoteshApi.disableAdb();
        showToast('Wireless ADB dimatikan');
      } else {
        await remoteshApi.enableAdb(5555);
        showToast('Wireless ADB aktif di port 5555');
      }
      await refreshAll();
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      busy = false;
    }
  }

  async function addAdbKey(key: string): Promise<boolean> {
    busy = true;
    try {
      await remoteshApi.addAdbKey(key);
      showToast('Kunci ADB PC berhasil diotorisasi');
      await refreshAll();
      return true;
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
      return false;
    } finally {
      busy = false;
    }
  }

  function handleTabKeydown(e: KeyboardEvent, index: number) {
    let next = index;
    if (e.key === 'ArrowRight') next = (index + 1) % TABS.length;
    else if (e.key === 'ArrowLeft') next = (index - 1 + TABS.length) % TABS.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = TABS.length - 1;
    else return;
    e.preventDefault();
    activeTab = TABS[next].id;
  }

  const sshProof = $derived.by(() => {
    if (!status) return { ok: false, text: 'Memuat...' };
    if (!status.sshRunning) return { ok: false, text: 'Mati' };
    if (checking) return { ok: true, text: `Hidup (PID ${status.sshPid}), menguji banner...` };
    if (checkResult?.localOk) return { ok: true, text: `Berfungsi (${checkResult.localBanner})` };
    return { ok: false, text: `PID ${status.sshPid} aktif, port :${status.localPort} belum merespons` };
  });

  const remoteProof = $derived.by(() => {
    if (!status) return { ok: false, text: '-' };
    if (!status.playitLinked) return { ok: false, text: 'Belum dihubungkan ke playit.gg' };
    if (!status.sshRunning) return { ok: false, text: 'Terhubung (menunggu SSH dinyalakan)' };
    if (!status.publicAddr) return { ok: false, text: `Agent ${status.playitPhase}, alamat publik belum diisi` };
    if (checking) return { ok: true, text: `Menguji ${status.publicAddr}...` };
    if (checkResult?.publicState === 'ok') return { ok: true, text: `Tembus publik (${checkResult.publicBanner})` };
    if (checkResult?.publicState === 'fail') return { ok: false, text: `Gagal jangkau ${status.publicAddr}` };
    return { ok: true, text: `Agent ${status.playitPhase}` };
  });

  onMount(() => {
    void refreshAll();
  });
</script>

<header class="sticky top-0 z-20 border-b border-[var(--border)] bg-[var(--surface)]">
  <div class="mx-auto flex max-w-[640px] items-center justify-between gap-3 px-4 py-2.5">
    <div class="min-w-0">
      <h1 class="m-0 text-lg font-bold leading-tight text-[var(--fg)]">RemoteSH</h1>
      <p class="m-0 mt-0.5 truncate text-xs font-mono text-[var(--muted)]">
        {status?.version || 'v1.1.0'}{status?.susfsVersion ? ` | SuSFS ${status.susfsVersion}` : ' | SSH Root Android'}
      </p>
    </div>
    <div class="flex items-center gap-2 shrink-0">
      <span
        class="rounded border px-2 py-0.5 text-xs font-bold font-mono whitespace-nowrap"
        style:border-color={status?.sshRunning ? 'var(--ok-bg)' : 'var(--border-strong)'}
        style:background-color={status?.sshRunning ? 'var(--ok-bg)' : 'var(--bg)'}
        style:color={status?.sshRunning ? '#ffffff' : 'var(--muted)'}
      >
        {status ? (status.sshRunning ? 'AKTIF' : 'MATI') : 'MEMUAT'}
      </span>
      <button
        type="button"
        disabled={busy || loadingInitial}
        onclick={refreshAll}
        class="min-h-11 rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-3 text-xs font-semibold text-[var(--fg)] disabled:opacity-50"
      >
        Refresh
      </button>
    </div>
  </div>
</header>

<main class="mx-auto flex max-w-[640px] flex-col gap-3.5 px-4 pt-3.5 pb-24 sm:pb-6">
  <!-- Inline segmented tab bar for >= 640px -->
  <nav aria-label="Navigasi utama" class="hidden sm:block rounded-xl border border-[var(--border)] bg-[var(--surface)] p-1.5">
    <div role="tablist" class="grid grid-cols-3 gap-2">
    {#each TABS as tab, i (tab.id)}
      <button
        id={`tab-desktop-${tab.id}`}
        type="button"
        role="tab"
        aria-selected={activeTab === tab.id}
        aria-controls={`panel-${tab.id}`}
        tabindex={activeTab === tab.id ? 0 : -1}
        onclick={() => (activeTab = tab.id)}
        onkeydown={(e) => handleTabKeydown(e, i)}
        class="min-h-11 rounded-lg text-sm font-semibold transition-colors"
        style:background-color={activeTab === tab.id ? 'var(--accent)' : 'transparent'}
        style:color={activeTab === tab.id ? 'var(--accent-fg)' : 'var(--muted)'}
      >
        {tab.label}
      </button>
    {/each}
    </div>
  </nav>

  {#if loadError}
    <div role="alert" class="rounded-xl border border-[var(--err)] bg-[var(--surface)] p-3.5 text-xs text-[var(--err)] flex items-center justify-between gap-2">
      <span>{loadError}</span>
      <button
        type="button"
        onclick={refreshAll}
        class="min-h-11 shrink-0 rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-3 text-xs font-semibold text-[var(--fg)]"
      >
        Ulangi
      </button>
    </div>
  {/if}

  {#if loadingInitial && !status}
    <section class="rounded-xl border border-[var(--border)] bg-[var(--surface)] p-6 text-center">
      <p class="m-0 text-sm font-mono text-[var(--muted)]">Memuat status RemoteSH...</p>
    </section>
  {:else if status}
    {#if restartNeeded && status.sshRunning}
      <div role="status" class="rounded-xl border border-[var(--warn)] bg-[var(--surface)] p-3.5 flex items-center justify-between gap-3">
        <p class="m-0 text-xs text-[var(--fg)]">
          Konfigurasi berubah. Mulai ulang SSH agar setelan baru berlaku.
        </p>
        <button
          type="button"
          disabled={busy}
          onclick={restartSsh}
          class="min-h-11 shrink-0 rounded-lg bg-[var(--accent)] px-3 text-xs font-semibold text-[var(--accent-fg)] disabled:opacity-50"
        >
          Restart SSH
        </button>
      </div>
    {/if}

    <!-- TAB 1: SSH -->
    <div
      id="panel-ssh"
      role="tabpanel"
      aria-labelledby="tab-desktop-ssh"
      hidden={activeTab !== 'ssh'}
      class="flex flex-col gap-3.5"
    >
      <section class="rounded-xl border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-col gap-3">
        <button
          type="button"
          disabled={busy}
          onclick={toggleSsh}
          class="min-h-12 w-full rounded-lg px-4 text-base font-semibold text-white disabled:opacity-50"
          style:background-color={status.sshRunning ? 'var(--err-bg)' : 'var(--accent)'}
        >
          {status.sshRunning ? 'Stop SSH' : 'Start SSH'}
        </button>

        <div class="flex flex-col gap-2 border-t border-[var(--border)] pt-3 text-xs">
          <div class="flex items-center justify-between gap-2">
            <span class="text-[var(--muted)]">Server SSH</span>
            <span class="font-mono text-right" style:color={sshProof.ok ? 'var(--ok)' : 'var(--muted)'}>
              {sshProof.text}
            </span>
          </div>
          <div class="flex items-center justify-between gap-2">
            <span class="text-[var(--muted)]">Akses Publik</span>
            <span class="font-mono text-right" style:color={remoteProof.ok ? 'var(--ok)' : 'var(--warn)'}>
              {remoteProof.text}
            </span>
          </div>
        </div>
      </section>

      <ConnectionCard
        {status}
        {sessionPw}
        {busy}
        onGeneratePassword={() => void setPassword(generateStrongPassword(16))}
        onSetPassword={setPassword}
        onCopy={copyText}
      />

      <TunnelCard
        {status}
        {busy}
        {claim}
        publicAddrDraft={draft.publicAddr}
        onPublicAddrChange={(val) => (draft.publicAddr = val)}
        onSavePublicAddr={saveConfig}
        onClaimStart={claimStart}
        onClaimFinish={claimFinish}
        onSetSecret={setPlayitSecret}
        onClearSecret={clearPlayitSecret}
        onCopy={copyText}
      />
    </div>

    <!-- TAB 2: LAYAR (kept mounted so active mirror survives tab switch) -->
    <div
      id="panel-screen"
      role="tabpanel"
      aria-labelledby="tab-desktop-screen"
      hidden={activeTab !== 'screen'}
      class="flex flex-col gap-3.5"
    >
      <RemoteControllerCard {busy} />

      <ScrcpyCard
        {status}
        {busy}
        onToggleAdb={toggleAdb}
        onAddAdbKey={addAdbKey}
        onCopy={copyText}
      />
    </div>

    <!-- TAB 3: SETELAN -->
    <div
      id="panel-settings"
      role="tabpanel"
      aria-labelledby="tab-desktop-settings"
      hidden={activeTab !== 'settings'}
      class="flex flex-col gap-3.5"
    >
      <section class="rounded-xl border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-col gap-3">
        <div class="flex items-center justify-between gap-2">
          <h2 class="m-0 text-xs font-semibold uppercase tracking-wide text-[var(--muted)]">Konfigurasi Layanan</h2>
          <span class="font-mono text-xs text-[var(--muted)]">Port {status.localPort}</span>
        </div>

        <div class="flex items-center gap-2">
          <label class="text-sm text-[var(--fg)] flex-1" for="cfg-port">Port Lokal SSH</label>
          <input
            id="cfg-port"
            type="number"
            min="1"
            max="65535"
            bind:value={draft.localPort}
            class="min-h-11 w-28 rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-3 font-mono text-sm text-[var(--fg)]"
          />
        </div>

        <div class="flex items-center gap-2">
          <label class="text-sm text-[var(--fg)] flex-1" for="cfg-max-log">Batas Ukuran Log (KB)</label>
          <input
            id="cfg-max-log"
            type="number"
            min="16"
            max="4096"
            bind:value={draft.maxLogKb}
            class="min-h-11 w-28 rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-3 font-mono text-sm text-[var(--fg)]"
          />
        </div>

        <label class="min-h-11 flex items-center justify-between gap-3 text-sm">
          <span>Izinkan akses LAN (Wi-Fi lokal)</span>
          <input type="checkbox" bind:checked={draft.listenLan} class="h-5 w-5 accent-[var(--accent)]" />
        </label>

        <label class="min-h-11 flex items-center justify-between gap-3 text-sm">
          <span>Jalankan otomatis setelah reboot</span>
          <input type="checkbox" bind:checked={draft.autostart} class="h-5 w-5 accent-[var(--accent)]" />
        </label>

        <label class="min-h-11 flex items-center justify-between gap-3 text-sm">
          <span>Aktifkan pencatatan log</span>
          <input type="checkbox" bind:checked={draft.logEnabled} class="h-5 w-5 accent-[var(--accent)]" />
        </label>

        <label class="min-h-11 flex items-center justify-between gap-3 text-sm">
          <span>Sembunyikan proses via SuSFS</span>
          <input type="checkbox" bind:checked={draft.susfsHide} class="h-5 w-5 accent-[var(--accent)]" />
        </label>

        <button
          type="button"
          disabled={busy}
          onclick={saveConfig}
          class="min-h-11 w-full rounded-lg bg-[var(--accent)] px-3.5 text-sm font-semibold text-[var(--accent-fg)] disabled:opacity-50"
        >
          Simpan Pengaturan
        </button>
      </section>

      <section class="rounded-xl border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-col gap-3">
        <h2 class="m-0 text-xs font-semibold uppercase tracking-wide text-[var(--muted)]">
          SSH Public Keys ({keys.length})
        </h2>

        {#if keys.length === 0}
          <p class="m-0 rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3 text-xs text-[var(--muted)]">
            Belum ada SSH public key terdaftar. Tambahkan key di bawah untuk login tanpa password.
          </p>
        {:else}
          <div class="flex flex-col gap-2">
            {#each keys as item (item.index)}
              <div class="flex items-center gap-2 rounded-lg border border-[var(--border)] bg-[var(--bg)] px-3 py-1.5">
                <span class="flex-1 truncate font-mono text-xs text-[var(--fg)]">{item.key}</span>
                <button
                  type="button"
                  disabled={busy}
                  onclick={() => deleteKey(item.index)}
                  class="min-h-11 shrink-0 rounded-lg bg-[var(--err-bg)] px-3 text-xs font-semibold text-white disabled:opacity-50"
                >
                  Hapus
                </button>
              </div>
            {/each}
          </div>
        {/if}

        <div class="flex flex-col gap-2">
          <label for="new-ssh-key" class="text-xs font-semibold text-[var(--muted)]">Tambah Public Key</label>
          <div class="flex items-center gap-2">
            <input
              id="new-ssh-key"
              type="text"
              bind:value={newKey}
              placeholder="ssh-ed25519 AAAA..."
              class="min-h-11 w-full rounded-lg border border-[var(--border-strong)] bg-[var(--bg)] px-3 font-mono text-xs text-[var(--fg)]"
            />
            <button
              type="button"
              disabled={busy || !newKey.trim()}
              onclick={addKey}
              class="min-h-11 shrink-0 rounded-lg border border-[var(--border-strong)] bg-[var(--surface)] px-3 text-xs font-semibold text-[var(--fg)] disabled:opacity-50"
            >
              Tambah
            </button>
          </div>
        </div>
      </section>

      <section class="rounded-xl border border-[var(--border)] bg-[var(--surface)] p-4 flex flex-col gap-3">
        <h2 class="m-0 text-xs font-semibold uppercase tracking-wide text-[var(--muted)]">Log Sistem</h2>
        <div class="grid grid-cols-2 sm:grid-cols-4 gap-2">
          <button
            type="button"
            disabled={loadingLog}
            onclick={() => loadLog('ssh')}
            class="min-h-11 rounded-lg border border-[var(--border-strong)] px-3 text-xs font-semibold"
            style:background-color={activeLogWhich === 'ssh' ? 'var(--accent)' : 'var(--bg)'}
            style:color={activeLogWhich === 'ssh' ? 'var(--accent-fg)' : 'var(--fg)'}
          >
            Log SSH
          </button>
          <button
            type="button"
            disabled={loadingLog}
            onclick={() => loadLog('playit')}
            class="min-h-11 rounded-lg border border-[var(--border-strong)] px-3 text-xs font-semibold"
            style:background-color={activeLogWhich === 'playit' ? 'var(--accent)' : 'var(--bg)'}
            style:color={activeLogWhich === 'playit' ? 'var(--accent-fg)' : 'var(--fg)'}
          >
            Log playitd
          </button>
          <button
            type="button"
            disabled={loadingLog}
            onclick={() => loadLog('wsproxy')}
            class="min-h-11 rounded-lg border border-[var(--border-strong)] px-3 text-xs font-semibold"
            style:background-color={activeLogWhich === 'wsproxy' ? 'var(--accent)' : 'var(--bg)'}
            style:color={activeLogWhich === 'wsproxy' ? 'var(--accent-fg)' : 'var(--fg)'}
          >
            Log wsproxy
          </button>
          <button
            type="button"
            disabled={busy}
            onclick={clearLogs}
            class="min-h-11 rounded-lg border border-[var(--border-strong)] bg-[var(--surface)] px-3 text-xs font-semibold text-[var(--muted)] disabled:opacity-50"
          >
            Bersihkan
          </button>
        </div>

        {#if logText || loadingLog}
          <pre class="m-0 max-h-60 overflow-auto rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3 font-mono text-xs whitespace-pre-wrap break-all text-[var(--fg)]">{loadingLog ? 'Memuat...' : logText}</pre>
        {/if}
      </section>
    </div>
  {/if}
</main>

<!-- Fixed bottom tab bar for mobile (<640px) -->
<nav
  aria-label="Navigasi bawah"
  class="sm:hidden fixed inset-x-0 bottom-0 z-20 border-t border-[var(--border)] bg-[var(--surface)] px-3 pt-2"
  style:padding-bottom="calc(var(--window-inset-bottom, 0px) + 8px)"
>
  <div role="tablist" class="grid grid-cols-3 gap-2">
  {#each TABS as tab, i (tab.id)}
    <button
      id={`tab-mobile-${tab.id}`}
      type="button"
      role="tab"
      aria-selected={activeTab === tab.id}
      aria-controls={`panel-${tab.id}`}
      tabindex={activeTab === tab.id ? 0 : -1}
      onclick={() => (activeTab = tab.id)}
      onkeydown={(e) => handleTabKeydown(e, i)}
      class="min-h-11 rounded-lg text-sm font-semibold transition-colors"
      style:background-color={activeTab === tab.id ? 'var(--accent)' : 'transparent'}
      style:color={activeTab === tab.id ? 'var(--accent-fg)' : 'var(--muted)'}
    >
      {tab.label}
    </button>
  {/each}
  </div>
</nav>

{#if toastMsg}
  <div
    role="status"
    aria-live="polite"
    class="fixed left-1/2 bottom-20 sm:bottom-5 z-30 max-w-[90vw] -translate-x-1/2 rounded-lg border border-[var(--border-strong)] bg-[var(--fg)] px-4 py-2.5 text-center text-[13px] font-semibold text-[var(--bg)]"
  >
    {toastMsg}
  </div>
{/if}
