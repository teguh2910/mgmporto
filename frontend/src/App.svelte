<script>
  import { onMount } from 'svelte';
  import { listHoldings, createHolding, updateHolding, deleteHolding } from './lib/api.js';

  let holdings = $state([]);
  let error = $state('');
  let btcIDR = $state(821000000); // fallback
  let btcUSD = $state(52000);
  let live = $state(false);

  const emptyForm = () => ({ kind: 'btc', label: '', amount: '', note: '' });
  let form = $state(emptyForm());
  let editingId = $state(null);

  const idr = (n) => new Intl.NumberFormat('id-ID', { style: 'currency', currency: 'IDR', maximumFractionDigits: 0 }).format(n);
  const wib = (epoch) =>
    new Intl.DateTimeFormat('id-ID', { timeZone: 'Asia/Jakarta', dateStyle: 'medium', timeStyle: 'medium', hour12: false })
      .format(new Date(epoch * 1000)).replace(/\./g, ':') + ' WIB';
  const digits = (v) => String(v ?? '').replace(/\D/g, '');
  const thousands = (v) => (digits(v) ? Number(digits(v)).toLocaleString('id-ID') : '');
  let now = $state(Math.floor(Date.now() / 1000));
  const usd = (n) => new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).format(n);

  const btcQty = $derived(holdings.filter((h) => h.kind === 'btc').reduce((s, h) => s + h.amount, 0));
  const cashIDR = $derived(holdings.filter((h) => h.kind === 'cash').reduce((s, h) => s + h.amount, 0));
  const btcValue = $derived(btcQty * btcIDR);
  const total = $derived(btcValue + cashIDR);
  const usdRate = $derived(btcIDR / btcUSD);
  const btcPct = $derived(total > 0 ? (btcValue / total) * 100 : 50);
  const cashPct = $derived(100 - btcPct);
  const dev = $derived(btcPct - 50);

  const advice = $derived.by(() => {
    if (Math.abs(dev) <= 5)
      return { title: 'Zona Aman (No Action)', cls: 'ok', desc: 'Rasio mendekati 50:50. Pertahankan posisi.' };
    if (dev > 5)
      return { title: 'Jual Sebagian BTC (Take Profit)', cls: 'warn', desc: `Kelebihan porsi BTC ~${idr(btcValue - total / 2)}. Alokasikan ke Cash.` };
    return { title: 'Beli BTC (Buy The Dip)', cls: 'cash', desc: `Kelebihan Kas ~${idr(cashIDR - total / 2)}. Serok Bitcoin.` };
  });

  async function load() {
    try { holdings = await listHoldings(); error = ''; }
    catch (e) { error = 'Gagal memuat data: ' + e.message; }
  }

  async function fetchPrice() {
    try {
      const r = await fetch('https://api.coingecko.com/api/v3/simple/price?ids=bitcoin&vs_currencies=idr,usd');
      const d = await r.json();
      btcIDR = d.bitcoin.idr; btcUSD = d.bitcoin.usd; live = true;
    } catch { live = false; }
  }

  async function submit(e) {
    e.preventDefault();
    const payload = { ...form, amount: Number(form.amount) };
    try {
      if (editingId) await updateHolding(editingId, payload);
      else await createHolding(payload);
      cancel();
      await load();
    } catch (err) { error = err.message; }
  }

  function edit(h) {
    editingId = h.id;
    form = { kind: h.kind, label: h.label, amount: h.kind === 'cash' ? String(Math.round(h.amount)) : h.amount, note: h.note };
    error = '';
  }

  function cancel() { editingId = null; form = emptyForm(); }

  async function remove(h) {
    if (!confirm(`Hapus "${h.label}"?`)) return;
    try { await deleteHolding(h.id); if (editingId === h.id) cancel(); await load(); }
    catch (err) { error = err.message; }
  }

  onMount(() => {
    load(); fetchPrice();
    const t = setInterval(fetchPrice, 60000);
    const c = setInterval(() => (now = Math.floor(Date.now() / 1000)), 1000);
    return () => { clearInterval(t); clearInterval(c); };
  });
</script>

<main>
  <header>
    <div>
      <h1>Portofolio 50:50</h1>
      <p class="sub">Strategi Defensif & Disiplin Menuju 2030</p>
    </div>
    <span class="sub">{wib(now)}</span>
    <span class="pill" class:off={!live}>{live ? 'Live API Connected' : 'Offline / Fallback Mode'}</span>
  </header>

  {#if error}<div class="error">{error}</div>{/if}

  <div class="grid3">
    <div class="card">
      <div class="label">Total Nilai Portofolio</div>
      <div class="big">{idr(total)}</div>
      <div class="sub">{usd(total / usdRate)} USD</div>
    </div>
    <div class="card">
      <div class="label">Harga Spot Bitcoin (IDR)</div>
      <div class="big btc">{idr(btcIDR)}</div>
      <div class="sub">{usd(btcUSD)} USD</div>
    </div>
    <div class="card">
      <div class="label">Status Aksi Rebalancing</div>
      <div class="big {advice.cls}" style="font-size:1.1rem">{advice.title}</div>
      <div class="sub">{advice.desc}</div>
    </div>
  </div>

  <div class="card">
    <h2>Komposisi Aktual vs Target (50:50)</h2>
    <div class="bar">
      <div style="width:{btcPct}%; background:var(--btc)"></div>
      <div style="width:{cashPct}%; background:var(--cash)"></div>
    </div>
    <p class="sub">
      <span class="btc">BTC {btcPct.toFixed(1)}%</span> · <span class="cash">Cash {cashPct.toFixed(1)}%</span>
      · Penyimpangan {Math.abs(dev).toFixed(1)}% · Threshold rebalancing ±10% (60:40)
    </p>
  </div>

  <div class="card">
    <h2>{editingId ? 'Ubah Kepemilikan' : 'Tambah Kepemilikan'}</h2>
    <form onsubmit={submit}>
      <label>Jenis
        <select bind:value={form.kind} onchange={() => (form.amount = '')}>
          <option value="btc">Bitcoin (BTC)</option>
          <option value="cash">Cash (IDR)</option>
        </select>
      </label>
      <label>Nama
        <input bind:value={form.label} required placeholder="mis. Cold wallet" />
      </label>
      <label>{form.kind === 'btc' ? 'Jumlah (BTC)' : 'Jumlah (IDR)'}
        {#if form.kind === 'cash'}
          <input
            type="text"
            inputmode="numeric"
            required
            placeholder="mis. 85.000.000"
            value={thousands(form.amount)}
            oninput={(e) => {
              form.amount = digits(e.currentTarget.value);
              e.currentTarget.value = thousands(form.amount);
            }}
          />
        {:else}
          <input type="number" step="any" min="0" bind:value={form.amount} required />
        {/if}
      </label>
      <label>Catatan
        <input bind:value={form.note} placeholder="opsional" />
      </label>
      <div class="actions" style="justify-content:flex-start">
        <button type="submit">{editingId ? 'Simpan' : 'Tambah'}</button>
        {#if editingId}<button type="button" class="ghost" onclick={cancel}>Batal</button>{/if}
      </div>
    </form>
  </div>

  <div class="card">
    <h2>Daftar Kepemilikan</h2>
    <table>
      <thead>
        <tr><th>Jenis</th><th>Nama</th><th class="num">Jumlah</th><th class="num">Nilai (IDR)</th><th>Catatan</th><th>Dibuat</th><th>Diperbarui</th><th></th></tr>
      </thead>
      <tbody>
        {#each holdings as h (h.id)}
          <tr>
            <td><span class="badge {h.kind}">{h.kind.toUpperCase()}</span></td>
            <td>{h.label}</td>
            <td class="num">{h.kind === 'btc' ? h.amount + ' BTC' : idr(h.amount)}</td>
            <td class="num">{idr(h.kind === 'btc' ? h.amount * btcIDR : h.amount)}</td>
            <td class="sub">{h.note}</td>
            <td class="sub">{wib(h.created_at)}</td>
            <td class="sub">{wib(h.updated_at)}</td>
            <td class="actions">
              <button class="small ghost" onclick={() => edit(h)}>Ubah</button>
              <button class="small danger" onclick={() => remove(h)}>Hapus</button>
            </td>
          </tr>
        {:else}
          <tr><td colspan="8" class="sub">Belum ada data. Tambahkan kepemilikan di atas.</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
</main>
