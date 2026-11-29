// penix.dev: copy buttons, and the swarm behind the page. swarm.wasm moves the
// particles and shades every character cell; this file feeds it the layout,
// scroll and pointer, and copies its two RGBA buffers to canvas 2D.

for (const button of document.querySelectorAll('[data-copy]')) {
  button.addEventListener('click', () => {
    navigator.clipboard?.writeText(button.dataset.copy).then(() => {
      button.classList.add('copied');
      setTimeout(() => button.classList.remove('copied'), 1600);
    }, () => {});
  });
}

const MAX_PIXELS = 2048 * 1280;
const sky = document.querySelector('.sky');
if (sky) swarm().catch(() => document.documentElement.classList.add('no-swarm'));

async function swarm() {
  const url = new URL('swarm.wasm' + new URL(import.meta.url).search, import.meta.url);
  const { instance } = await WebAssembly.instantiate(await (await fetch(url)).arrayBuffer());
  const e = instance.exports;
  const glow = document.createElement('canvas');
  const ascii = document.createElement('canvas');
  glow.className = 'glow';
  ascii.className = 'ascii';
  const gctx = glow.getContext('2d', { alpha: false });
  const actx = ascii.getContext('2d');
  if (!gctx || !actx) throw new Error('no canvas 2d');
  sky.append(glow, ascii);

  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const forms = [...document.querySelectorAll('[data-form]')].map((el) => ({
    id: +el.dataset.form,
    el: el.querySelector('.stage') || el,
    r: [0, 0, 0, 0],
  }));
  // data-calm="live" marks a sticky element, which is measured every frame.
  const calms = [...document.querySelectorAll('[data-calm]')].map((el) => ({ el, live: el.dataset.calm === 'live', r: [0, 0, 0, 0] }));
  const caption = document.querySelector('.caption');

  // f: framebuffer pixels per CSS pixel. The canvas is drawn at a whole number
  // of device pixels per framebuffer pixel, so the glyphs stay crisp.
  let W = 0, H = 0, f = 1, n = 0, fbImage, glowImage;

  function layout() {
    const w = sky.clientWidth, h = sky.clientHeight;
    if (w === W && Math.abs(h - H) < 120) return false;
    W = w;
    H = h;
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    const small = w < 720;
    let k = Math.max(1, Math.round((small ? 1 : 1.5) * dpr));
    while (Math.ceil((w * dpr) / k) * Math.ceil((h * dpr) / k) > MAX_PIXELS) k++;
    const fw = Math.ceil((w * dpr) / k), fh = Math.ceil((h * dpr) / k);
    const cols = Math.ceil(fw / 6), rows = Math.ceil(fh / 10);
    f = dpr / k;
    ascii.width = fw;
    ascii.height = fh;
    ascii.style.width = fw / f + 'px';
    ascii.style.height = fh / f + 'px';
    glow.width = cols;
    glow.height = rows;
    glow.style.width = (cols * 6) / f + 'px';
    glow.style.height = (rows * 10) / f + 'px';
    // Pages without formations (the docs) only have flocks, so fewer of them.
    n = Math.round(Math.min(16000, Math.max(3000, cols * rows * (small ? 0.6 : 0.62) * (forms.length ? 1 : 0.55))));
    e.init(fw, fh, n, small ? 1 : 0);
    const mem = e.memory.buffer;
    fbImage = new ImageData(new Uint8ClampedArray(mem, e.fb(), fw * fh * 4), fw, fh);
    glowImage = new ImageData(new Uint8ClampedArray(mem, e.glow(), cols * rows * 4), cols, rows);
    return true;
  }

  // Rectangles in document coordinates, so scrolling needs no layout reads.
  function measure() {
    const y = scrollY;
    for (const item of [...forms, ...calms]) {
      const b = item.el.getBoundingClientRect();
      item.r = [b.left, b.top + y, b.right, b.bottom + y];
    }
  }

  function put() {
    actx.putImageData(fbImage, 0, 0);
    gctx.putImageData(glowImage, 0, 0);
  }

  function feedCalm(y) {
    let k = 0;
    for (const c of calms) {
      if (c.live) {
        const b = c.el.getBoundingClientRect();
        c.r = [b.left, b.top + y, b.right, b.bottom + y];
      }
      const top = c.r[1] - y, bottom = c.r[3] - y;
      if (bottom < -40 || top > H + 40 || k === 16) continue;
      // 0: push out of it, 1: push only up or down, 2: too big to leave, just dim.
      const kind = c.r[2] - c.r[0] > W * 0.8 ? (c.r[3] - c.r[1] > H ? 2 : 1) : 0;
      e.calm(k++, c.r[0] * f, top * f, c.r[2] * f, bottom * f, kind);
    }
    e.calms(k);
  }

  function feedStage(slot, form, y) {
    if (form) e.stage(slot, form.r[0] * f, (form.r[1] - y) * f, form.r[2] * f, (form.r[3] - y) * f);
  }

  if (still) {
    // One static frame of the first formation, scrolling away with the page.
    sky.classList.add('still');
    e.still(1);
    const draw = () => {
      W = 0;
      layout();
      measure();
      e.morph(forms[0]?.id ?? 0);
      feedStage(0, forms[0], 0);
      feedCalm(0);
      e.settle(8);
      e.render();
      put();
    };
    draw();
    addEventListener('resize', draw);
    return;
  }

  layout();
  measure();
  addEventListener('resize', () => {
    layout();
    measure();
  });
  new ResizeObserver(measure).observe(document.body);
  document.fonts?.ready.then(measure);

  let px = 0, py = 0, on = false;
  addEventListener('pointermove', (ev) => {
    px = ev.clientX;
    py = ev.clientY;
    on = true;
  }, { passive: true });
  addEventListener('pointerdown', (ev) => {
    if (ev.button === 0) e.burst(ev.clientX * f, ev.clientY * f);
  }, { passive: true });
  const off = (ev) => {
    if (ev.pointerType === 'touch' || !ev.relatedTarget) on = false;
  };
  addEventListener('pointerup', (ev) => ev.pointerType === 'touch' && (on = false), { passive: true });
  addEventListener('pointercancel', off, { passive: true });
  document.addEventListener('pointerout', off, { passive: true });
  addEventListener('blur', () => (on = false));

  let cur = null, prev = null, last = performance.now(), lastY = scrollY, cost = 4, frames = 0, shown = last;
  if (!forms.length) e.morph(0);

  function frame(now) {
    requestAnimationFrame(frame);
    const ms = now - last;
    if (ms > 0 && ms < 12) return; // hold 120 Hz screens to about 60 fps
    const dt = ms > 0 ? Math.min(ms / 1000, 1 / 30) : 1 / 60;
    last = now;
    const y = scrollY;
    e.scroll(((y - lastY) / dt) * f);
    lastY = y;
    // The formation whose stage shows most, holding on to the current one a
    // little so a stage at the edge doesn't flicker between two.
    let best = null, most = -Infinity;
    for (const form of forms) {
      const visible = Math.min(form.r[3] - y, H) - Math.max(form.r[1] - y, 0) + (form === cur ? H * 0.12 : 0);
      if (visible > most) [best, most] = [form, visible];
    }
    if (best && best !== cur) {
      prev = cur;
      cur = best;
      e.morph(cur.id);
    }
    feedStage(0, cur, y);
    feedStage(1, prev, y);
    feedCalm(y);
    e.pointer(px * f, py * f, on ? 1 : 0);
    const t0 = performance.now();
    e.step(dt);
    e.render();
    put();
    cost = cost * 0.96 + (performance.now() - t0) * 0.04;
    frames++;
    if (now - shown > 1000) {
      if (cost > 11 && n > 1500) n = e.count(Math.round(n * 0.8));
      if (caption) caption.textContent = `${n.toLocaleString('en')} particles, drawn in WebAssembly at ${Math.round((frames * 1000) / (now - shown))} fps`;
      frames = 0;
      shown = now;
    }
  }
  requestAnimationFrame(frame);
}
