<script>
  import { onMount } from 'svelte';
  import { createTrade, listTrades, undoTrade, getPrice, listHoldings, createHolding, updateHolding, deleteHolding } from './lib/api.js';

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

  // ---- Jual BTC ----
  let sales = $state([]); // riwayat transaksi (jual & beli)
  let side = $state('sell'); // 'sell' | 'buy'
  const isSell = $derived(side === 'sell');
  let sellBtcId = $state(null);
  let sellCashId = $state(null);
  let sellQty = $state('');
  let sellPriceRaw = $state(null); // null = ikuti harga live
  let sellFeeRaw = $state('');
  let sellNote = $state('');
  let sellBusy = $state(false);

  const btcHoldings = $derived(holdings.filter((h) => h.kind === 'btc'));
  const cashHoldings = $derived(holdings.filter((h) => h.kind === 'cash'));
  const srcBtc = $derived(btcHoldings.find((h) => h.id === sellBtcId) ?? btcHoldings[0]);
  const dstCash = $derived(cashHoldings.find((h) => h.id === sellCashId) ?? cashHoldings[0]);
  $effect(() => {
    if (btcHoldings.length && !btcHoldings.some((h) => h.id === sellBtcId)) sellBtcId = btcHoldings[0].id;
    if (cashHoldings.length && !cashHoldings.some((h) => h.id === sellCashId)) sellCashId = cashHoldings[0].id;
  });
  const sellPrice = $derived(sellPriceRaw === null ? Math.round(btcIDR) : Number(digits(sellPriceRaw)) || 0);
  const sellFee = $derived(Number(digits(sellFeeRaw)) || 0);
  const qtyNum = $derived(Number(sellQty) || 0);
  const gross = $derived(qtyNum * sellPrice);
  const net = $derived(Math.round(isSell ? gross - sellFee : gross + sellFee)); // kas diterima (jual) / dibayar (beli)
  const overSell = $derived(
    isSell ? !!srcBtc && qtyNum > srcBtc.amount + 1e-9 : !!dstCash && net > dstCash.amount + 0.5
  );
  const maxBuyQty = $derived(dstCash && sellPrice > 0 ? Math.max(0, (dstCash.amount - sellFee) / sellPrice) : 0);
  const afterBtcQty = $derived(isSell ? Math.max(0, btcQty - qtyNum) : btcQty + qtyNum);
  const afterBtcValue = $derived(afterBtcQty * btcIDR);
  const afterCash = $derived(isSell ? cashIDR + net : Math.max(0, cashIDR - net));
  const afterBtcPct = $derived(afterBtcValue + afterCash > 0 ? (afterBtcValue / (afterBtcValue + afterCash)) * 100 : 50);
  const canSell = $derived(!!srcBtc && !!dstCash && qtyNum > 0 && sellPrice > 0 && net >= 0 && !overSell && !sellBusy);
  const sold = $derived(sales.filter((x) => x.side === 'sell'));
  const bought = $derived(sales.filter((x) => x.side === 'buy'));
  const sum = (arr, k) => arr.reduce((a, x) => a + x[k], 0);

  const fmtQty = (n) => (Math.round(n * 1e8) / 1e8).toString();
  function setQtyPct(p) {
    if (isSell) { if (srcBtc) sellQty = fmtQty(srcBtc.amount * p); }
    else sellQty = maxBuyQty > 0 ? fmtQty(maxBuyQty * p) : '';
  }
  function setQtyRebalance() {
    if (!srcBtc || sellPrice <= 0) return;
    const x = (isSell ? btcValue - cashIDR : cashIDR - btcValue) / (2 * sellPrice);
    const cap = isSell ? srcBtc.amount : maxBuyQty;
    sellQty = x > 0 ? fmtQty(Math.min(x, cap)) : '';
    error = x > 0 ? '' : isSell
      ? 'BTC belum melebihi porsi 50%, tidak perlu menjual untuk rebalancing.'
      : 'Cash belum melebihi porsi 50%, tidak perlu membeli untuk rebalancing.';
  }

  async function submitSale(e) {
    e.preventDefault();
    if (!canSell) return;
    if (!confirm(`${isSell ? 'Jual' : 'Beli'} ${fmtQty(qtyNum)} BTC @ ${idr(sellPrice)}?\nKas ${isSell ? 'bertambah' : 'berkurang'} ${idr(net)}.`)) return;
    sellBusy = true;
    try {
      await createTrade({
        side, btc_id: srcBtc.id, cash_id: dstCash.id, qty: qtyNum,
        price_idr: sellPrice, fee_idr: sellFee, note: sellNote,
      });
      sellQty = ''; sellPriceRaw = null; sellFeeRaw = ''; sellNote = ''; error = '';
      await load();
    } catch (err) { error = err.message; }
    sellBusy = false;
  }

  async function cancelSale(x) {
    if (!confirm(`Batalkan ${x.side === 'sell' ? 'penjualan' : 'pembelian'} ${fmtQty(x.qty)} BTC? Saldo BTC dan Cash akan dikembalikan.`)) return;
    try { await undoTrade(x.id); await load(); error = ''; }
    catch (err) { error = err.message; }
  }

  async function load() {
    try { [holdings, sales] = await Promise.all([listHoldings(), listTrades()]); error = ''; }
    catch (e) { error = 'Gagal memuat data: ' + e.message; }
  }

  let priceAt = $state(0);
  let prevBtc = $state(0);
  let tick = $state(''); // 'up' | 'down' | ''

  async function fetchPrice() {
    try {
      const p = await getPrice();
      if (!p.ok && !p.updated_at) { live = false; return; }
      live = p.ok;
      if (p.updated_at) {
        if (prevBtc && p.btc_idr !== btcIDR) tick = p.btc_idr > btcIDR ? 'up' : 'down';
        btcIDR = p.btc_idr; btcUSD = p.btc_idr / p.usdt_idr; priceAt = p.updated_at; prevBtc = p.btc_idr;
      }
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
    const t = setInterval(fetchPrice, 3000);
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
    <span class="pill" class:off={!live}>{live ? 'Indodax Live' : 'Offline / Fallback Mode'}</span>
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
      <div class="big btc {tick}">{idr(btcIDR)} {tick === 'up' ? '▲' : tick === 'down' ? '▼' : ''}</div>
      <div class="sub">{usd(btcUSD)} USD · Indodax{priceAt ? ' · ' + wib(priceAt) : ''}</div>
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

  <div class="card" class:editing={editingId}>
    <div class="cardhead">
      <h2>{editingId ? 'Ubah Kepemilikan' : 'Tambah Kepemilikan'}</h2>
      {#if editingId}<span class="editpill">✎ Mode ubah</span>{/if}
    </div>
    <form class="tgrid" onsubmit={submit}>
      <div class="c4 field">
        <label for="h-kind">Jenis aset</label>
        <select id="h-kind" bind:value={form.kind} onchange={() => (form.amount = '')}>
          <option value="btc">₿ Bitcoin (BTC)</option>
          <option value="cash">Rp Cash (IDR)</option>
        </select>
      </div>
      <div class="c4 field">
        <label for="h-label">Nama</label>
        <input id="h-label" bind:value={form.label} required placeholder={form.kind === 'btc' ? 'mis. Cold wallet' : 'mis. Rekening harian'} />
      </div>
      <div class="c4 field">
        <label for="h-amount">Jumlah</label>
        {#if form.kind === 'cash'}
          <div class="affix">
            <span class="prefix">Rp</span>
            <input id="h-amount" type="text" inputmode="numeric" required placeholder="85.000.000"
              value={thousands(form.amount)}
              oninput={(e) => { form.amount = digits(e.currentTarget.value); e.currentTarget.value = thousands(form.amount); }} />
          </div>
        {:else}
          <div class="affix">
            <input id="h-amount" type="number" step="any" min="0" bind:value={form.amount} required placeholder="0.00000000" />
            <span class="suffix">BTC</span>
          </div>
        {/if}
      </div>
      <div class="c8 field">
        <label for="h-note">Catatan</label>
        <input id="h-note" bind:value={form.note} placeholder="opsional, mis. dana darurat" />
      </div>
      <div class="c4 formactions">
        <button type="submit" class="primary">{editingId ? 'Simpan perubahan' : '+ Tambah'}</button>
        {#if editingId}<button type="button" class="ghost" onclick={cancel}>Batal</button>{/if}
      </div>
    </form>
  </div>

  <div class="card trade">
    <div class="seg" role="tablist">
      <button type="button" class="seg-btn sell" class:active={isSell} onclick={() => { side = 'sell'; sellQty = ''; }}>
        <span>▼</span> Jual BTC
      </button>
      <button type="button" class="seg-btn buy" class:active={!isSell} onclick={() => { side = 'buy'; sellQty = ''; }}>
        <span>▲</span> Beli BTC <small>dari Cash</small>
      </button>
    </div>

    {#if !btcHoldings.length || !cashHoldings.length}
      <p class="sub">Butuh minimal satu kepemilikan BTC dan satu Cash. Tambahkan dulu di form "Tambah Kepemilikan".</p>
    {:else}
      <form class="tgrid" onsubmit={submitSale}>
        <label class="c6">{isSell ? 'Jual dari BTC' : 'Tambahkan ke BTC'}
          <select bind:value={sellBtcId}>
            {#each btcHoldings as h (h.id)}<option value={h.id}>{h.label} · {h.amount} BTC</option>{/each}
          </select>
        </label>
        <label class="c6">{isSell ? 'Hasil masuk ke Cash' : 'Bayar dari Cash'}
          <select bind:value={sellCashId}>
            {#each cashHoldings as h (h.id)}<option value={h.id}>{h.label} · {idr(h.amount)}</option>{/each}
          </select>
        </label>

        <div class="c4 field">
          <label for="qty">Jumlah {isSell ? 'jual' : 'beli'}</label>
          <div class="affix">
            <input id="qty" type="number" step="any" min="0" bind:value={sellQty} placeholder="0.00000000" required />
            <span class="suffix">BTC</span>
          </div>
          <div class="chips">
            <button type="button" onclick={() => setQtyPct(0.25)}>25%</button>
            <button type="button" onclick={() => setQtyPct(0.5)}>50%</button>
            <button type="button" onclick={() => setQtyPct(1)}>{isSell ? 'Semua' : 'Maks'}</button>
            <button type="button" onclick={setQtyRebalance} title="Hitung jumlah agar komposisi kembali 50:50">⚖ 50:50</button>
          </div>
        </div>

        <div class="c4 field">
          <label for="price">Harga {isSell ? 'jual' : 'beli'} / BTC</label>
          <div class="affix">
            <span class="prefix">Rp</span>
            <input id="price" type="text" inputmode="numeric" value={thousands(sellPrice)}
              oninput={(e) => { sellPriceRaw = digits(e.currentTarget.value); e.currentTarget.value = thousands(sellPriceRaw); }} />
          </div>
          <div class="chips">
            {#if sellPriceRaw === null}
              <span class="livetag">● mengikuti harga live</span>
            {:else}
              <button type="button" onclick={() => (sellPriceRaw = null)}>↻ Pakai harga live</button>
            {/if}
          </div>
        </div>

        <div class="c4 field">
          <label for="fee">Biaya / fee</label>
          <div class="affix">
            <span class="prefix">Rp</span>
            <input id="fee" type="text" inputmode="numeric" placeholder="0" value={thousands(sellFeeRaw)}
              oninput={(e) => { sellFeeRaw = digits(e.currentTarget.value); e.currentTarget.value = thousands(sellFeeRaw); }} />
          </div>
        </div>

        <label class="c12">Catatan
          <input bind:value={sellNote} placeholder={isSell ? 'opsional, mis. take profit 1' : 'opsional, mis. buy the dip'} />
        </label>

        <div class="c12 summary" class:bad={overSell} class:empty={qtyNum <= 0}>
          {#if qtyNum <= 0}
            <span class="sub">Isi jumlah BTC untuk melihat ringkasan transaksi.</span>
          {:else if overSell}
            ⚠ {isSell ? `Melebihi saldo BTC (tersedia ${srcBtc.amount} BTC).` : `Kas tidak cukup (tersedia ${idr(dstCash.amount)}, dibutuhkan ${idr(net)}).`}
          {:else}
            <div class="srow"><span>Nilai transaksi</span><b>{idr(gross)}</b></div>
            <div class="srow"><span>Fee</span><b>{isSell ? '−' : '+'} {idr(sellFee)}</b></div>
            <div class="srow total"><span>{isSell ? 'Kas diterima' : 'Kas dibayar'}</span><b class={isSell ? 'ok' : 'down'}>{isSell ? '+' : '−'} {idr(net)}</b></div>
            <div class="srow"><span>Total BTC setelahnya</span><b>{fmtQty(afterBtcQty)} BTC</b></div>
            <div class="srow">
              <span>Komposisi</span>
              <b><span class="btc">{btcPct.toFixed(1)}%</span> → <span class="btc">{afterBtcPct.toFixed(1)}%</span> BTC
                <span class="sub">/ Cash {(100 - afterBtcPct).toFixed(1)}%</span></b>
            </div>
          {/if}
        </div>

        <button type="submit" class="c12 submitbtn {isSell ? 'sellbtn' : 'buybtn'}" disabled={!canSell}>
          {isSell ? 'Jual BTC' : 'Beli BTC'}{qtyNum > 0 && !overSell ? ` · ${fmtQty(qtyNum)} BTC` : ''}
        </button>
      </form>
    {/if}
  </div>

  <div class="card">
    <h2>Riwayat Transaksi BTC</h2>
    {#if sales.length}
      <p class="sub" style="margin-bottom:8px">
        Terjual {fmtQty(sum(sold, 'qty'))} BTC (diterima {idr(sum(sold, 'net_idr'))}) ·
        Dibeli {fmtQty(sum(bought, 'qty'))} BTC (dibayar {idr(sum(bought, 'net_idr'))}) · {sales.length} transaksi
      </p>
    {/if}
    <table>
      <thead>
        <tr><th>Waktu</th><th>Jenis</th><th class="num">BTC</th><th class="num">Harga</th><th class="num">Fee</th><th class="num">Kas</th><th>Rekening</th><th>Catatan</th><th></th></tr>
      </thead>
      <tbody>
        {#each sales as x (x.id)}
          <tr>
            <td class="sub">{wib(x.created_at)}</td>
            <td><span class="badge {x.side === 'sell' ? 'sell' : 'buy'}">{x.side === 'sell' ? 'JUAL' : 'BELI'}</span></td>
            <td class="num btc">{fmtQty(x.qty)}</td>
            <td class="num">{idr(x.price_idr)}</td>
            <td class="num sub">{idr(x.fee_idr)}</td>
            <td class="num {x.side === 'sell' ? 'ok' : 'down'}">{x.side === 'sell' ? '+' : '−'}{idr(x.net_idr)}</td>
            <td class="sub">{x.cash_label}</td>
            <td class="sub">{x.note}</td>
            <td class="actions"><button class="small danger" onclick={() => cancelSale(x)}>Batalkan</button></td>
          </tr>
        {:else}
          <tr><td colspan="9" class="sub">Belum ada transaksi.</td></tr>
        {/each}
      </tbody>
    </table>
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
