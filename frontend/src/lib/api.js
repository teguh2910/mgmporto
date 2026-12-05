async function req(path, opts = {}) {
  const res = await fetch('/api' + path, {
    headers: { 'Content-Type': 'application/json' },
    ...opts,
  });
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error(body.error || `HTTP ${res.status}`);
  }
  return res.status === 204 ? null : res.json();
}

export const listHoldings = () => req('/holdings');
export const createHolding = (h) => req('/holdings', { method: 'POST', body: JSON.stringify(h) });
export const updateHolding = (id, h) => req(`/holdings/${id}`, { method: 'PUT', body: JSON.stringify(h) });
export const deleteHolding = (id) => req(`/holdings/${id}`, { method: 'DELETE' });
