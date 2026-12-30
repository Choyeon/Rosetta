// The private article response carries no account fields. Only report an
// actual page visit, never a prerender that the browser might discard.
const article = document.querySelector('article.reader > script[data-view][data-edition]');
if (article) {
    // Native POST remains usable without JS. Only a confirmed response can
    // replace the SSR state. The optional history request never writes the UI.
    for (const form of document.querySelectorAll('.article-actions form')) {
        const field = form.hasAttribute('data-favorite-form') ? 'favorited' : 'liked';
        const count = form.parentElement.querySelector('[data-like-count]');
        form.addEventListener('submit', async event => {
            event.preventDefault();
            const button = form.querySelector('button');
            if (button.disabled) return;
            button.disabled = true;
            const error = form.parentElement.querySelector('[role="alert"]');
            error.textContent = '';
            try {
                const reply = await fetch(form.action, {
                    method: 'POST',
                    mode: 'same-origin',
                    redirect: 'error',
                    headers: { Accept: 'application/json' },
                    body: new URLSearchParams(new FormData(form)),
                });
                if (!reply.ok) throw new Error();
                const { data } = await reply.json();
                const pressed = data?.[field];
                if (typeof pressed !== 'boolean' || (count && typeof data.count !== 'string')) throw new Error();
                form.elements.namedItem(field).value = String(!pressed);
                button.setAttribute('aria-pressed', String(pressed));
                button.lastElementChild.textContent = pressed ? form.dataset.remove : form.dataset.add;
                if (count) count.textContent = data.count;
            } catch {
                error.textContent = form.dataset.error;
            } finally {
                button.disabled = false;
            }
        });
    }
    const report = () => {
        const slug = encodeURIComponent(article.dataset.view);
        fetch('/api/v1/posts/' + slug + '/view', {
            method: 'POST',
            mode: 'same-origin',
            headers: { 'X-Rosetta-Edition': article.dataset.edition },
        }).catch(() => {}); // Optional history must not interrupt reading.
    };
    if (document.prerendering) {
        document.addEventListener('prerenderingchange', report, { once: true });
    } else {
        report();
    }
} else if (document.querySelector('#editor, .set-schedule, #batch, #batch-confirm') || location.search.startsWith('?saved=')) {
    const { default: init } = await import('./editor.js');
    await init();
}
