// Constant bridge code. The single-use ticket is passed as a value, never evaluated.
if (!window.aetherOpenProgress) {
    const sources = new Map();
    window.aetherCloseProgress = id => {
        const source = sources.get(id);
        if (source) { source.close(); sources.delete(id); }
    };
    window.aetherOpenProgress = (id, ticket) => {
        const input = document.getElementById(id);
        if (!input || !window.EventSource) return false;
        const source = new EventSource('/api/events?' + new URLSearchParams({ticket}));
        sources.set(id, source);
        const send = value => {
            if (!input.isConnected) return;
            input.value = value;
            input.dispatchEvent(new Event('input'));
        };
        source.onmessage = e => {
            let data;
            try { data = JSON.parse(e.data); } catch { return; }
            if (['connected', 'enrichment:progress', 'resync'].includes(data?.type)) send('refresh');
        };
        source.onerror = () => {
            if (sources.get(id) !== source) return;
            window.aetherCloseProgress(id); // Never reuse a redeemed ticket.
            send('closed');
        };
        return true;
    };
}
