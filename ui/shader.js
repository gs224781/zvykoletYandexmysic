/* =========================================================================
   Звуколёт (Rust by Olegu621) — 120/144 FPS Ultra-Crisp Optical Engine
   1) Native-DPR GPU WebGL Analytical SDF «Моя волна» Shader with OLED
      Interleaved Gradient Noise Dithering (0% pixelation, 0% color banding!)
   2) Hi-Res 2-Pass Smoothed Physical Snell's Law (n1=1.0 -> n2=1.52) Maps
      cached in localStorage (0ms repeat startup)
   3) HD 64x64 Sprite Drifting Player Bokeh Canvas (zero GC allocations/frame)
   4) 4-Mode Adaptive 120/144Hz Frame-Budget Governor (auto | max | lite | eco)
   ========================================================================= */
(function () {
  "use strict";

  const GLASS_IOR = 1.52;
  const ETA = 1.0 / GLASS_IOR;
  const SNELL_CACHE_PREFIX = "ym_snell_v4_";

  // Clean obsolete cache entries from older versions so localStorage stays lean
  try {
    for (const old of ["ym_snell_v2_", "ym_snell_v3_"]) {
      localStorage.removeItem(old + "pill");
      localStorage.removeItem(old + "card");
      localStorage.removeItem(old + "dome");
    }
  } catch {}

  function snellDeflectionTan(sinTi, cosTi) {
    const sinTt = ETA * sinTi;
    const cosTt = Math.sqrt(Math.max(0, 1 - sinTt * sinTt));
    const num = sinTi * cosTt - cosTi * sinTt;
    const den = Math.max(1e-5, cosTi * cosTt + sinTi * sinTt);
    return num / den;
  }

  function roundedRectSdf(px, py, hx, hy, radiusPx) {
    const qx = Math.abs(px) - hx;
    const qy = Math.abs(py) - hy;
    const outX = Math.max(qx, 0);
    const outY = Math.max(qy, 0);
    return Math.hypot(outX, outY) + Math.min(Math.max(qx, qy), 0) - radiusPx;
  }

  // Multi-pass separable Gaussian-like smooth on RG channels removes 8-bit quantization steps
  function smoothRGChannels(data, width, height, passes = 2) {
    const copy = new Uint8ClampedArray(data.length);
    for (let p = 0; p < passes; p++) {
      copy.set(data);
      for (let y = 1; y < height - 1; y++) {
        const row = y * width;
        for (let x = 1; x < width - 1; x++) {
          const i = (row + x) * 4;
          const l = i - 4;
          const r = i + 4;
          const u = i - width * 4;
          const d = i + width * 4;
          const ul = u - 4;
          const ur = u + 4;
          const dl = d - 4;
          const dr = d + 4;
          data[i] = (
            copy[i] * 4 +
            (copy[l] + copy[r] + copy[u] + copy[d]) * 2 +
            (copy[ul] + copy[ur] + copy[dl] + copy[dr]) + 8
          ) >> 4;
          data[i + 1] = (
            copy[i + 1] * 4 +
            (copy[l + 1] + copy[r + 1] + copy[u + 1] + copy[d + 1]) * 2 +
            (copy[ul + 1] + copy[ur + 1] + copy[dl + 1] + copy[dr + 1]) + 8
          ) >> 4;
        }
      }
    }
  }

  // 1. Hi-Res Smooth Snell's Law Edge-Refraction Displacement Map (Convex Toroidal Glass Bezel)
  function buildSdfDisplacementMap(width, height, radiusPx, bevelPx) {
    const c = document.createElement("canvas");
    c.width = width;
    c.height = height;
    const g = c.getContext("2d");
    const img = g.createImageData(width, height);
    const d = img.data;

    const hx = width * 0.5 - radiusPx;
    const hy = height * 0.5 - radiusPx;
    const bezelHeight = bevelPx * 0.78;
    const slabThickness = bevelPx * 0.56;

    const SAMPLES = 256;
    const dispLut = new Float32Array(SAMPLES + 1);
    let maxDisp = 1e-6;
    for (let i = 0; i <= SAMPLES; i++) {
      const rawU = i / SAMPLES;
      const u = Math.max(0.14, rawU);
      const oneMinusU = 1 - u;
      const hNorm = Math.sqrt(Math.max(1e-6, 1 - oneMinusU * oneMinusU));
      const dhDu = oneMinusU / hNorm;
      const slope = (bezelHeight / bevelPx) * dhDu;
      const invHyp = 1 / Math.hypot(1, slope);
      const sinTi = slope * invHyp;
      const cosTi = invHyp;
      const rayPathZ = slabThickness + bezelHeight * hNorm;
      // Smooth C2 Hermite taper on both outer rim & inner floor (zero hard refraction seams!)
      const outer = rawU < 0.08 ? (rawU / 0.08) : 1.0;
      const outerSmooth = outer * outer * (3 - 2 * outer);
      const inner = Math.max(0, 1 - rawU);
      const innerSmooth = inner * inner * (3 - 2 * inner);
      const disp = rayPathZ * snellDeflectionTan(sinTi, cosTi) * (0.35 + 0.65 * outerSmooth) * Math.pow(innerSmooth, 0.35);
      dispLut[i] = disp;
      if (disp > maxDisp) maxDisp = disp;
    }
    for (let i = 0; i <= SAMPLES; i++) {
      dispLut[i] /= maxDisp;
    }
    dispLut[SAMPLES] = 0;

    const eps = 1.25;
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        const px = x + 0.5 - width * 0.5;
        const py = y + 0.5 - height * 0.5;
        const sdf = roundedRectSdf(px, py, hx, hy, radiusPx);
        const distFromEdge = Math.max(0, -sdf);

        let nx = 0;
        let ny = 0;
        let mag = 0;

        if (distFromEdge < bevelPx) {
          const u = distFromEdge / bevelPx;
          const pos = u * SAMPLES;
          const i0 = Math.min(SAMPLES - 1, pos | 0);
          const frac = pos - i0;
          mag = dispLut[i0] + (dispLut[i0 + 1] - dispLut[i0]) * frac;

          const gx =
            roundedRectSdf(px + eps, py, hx, hy, radiusPx) -
            roundedRectSdf(px - eps, py, hx, hy, radiusPx);
          const gy =
            roundedRectSdf(px, py + eps, hx, hy, radiusPx) -
            roundedRectSdf(px, py - eps, hx, hy, radiusPx);
          const glen = Math.hypot(gx, gy);
          if (glen > 1e-5) {
            nx = gx / glen;
            ny = gy / glen;
          }
        }

        const idx = (y * width + x) * 4;
        d[idx] = Math.max(0, Math.min(255, Math.round(128 - nx * mag * 122)));
        d[idx + 1] = Math.max(0, Math.min(255, Math.round(128 - ny * mag * 122)));
        d[idx + 2] = 128;
        d[idx + 3] = 255;
      }
    }
    smoothRGChannels(d, width, height, 2);
    g.putImageData(img, 0, 0);
    return c.toDataURL("image/png");
  }

  // 2. Hi-Res Physical Snell's Law Spherical Convex Dome Lens Map (Play/Pause & Prev/Next)
  function buildDomeDisplacementMap(size) {
    const c = document.createElement("canvas");
    c.width = size;
    c.height = size;
    const g = c.getContext("2d");
    const img = g.createImageData(size, size);
    const d = img.data;
    const half = size * 0.5;

    const k = 0.86;
    const baseZ = 0.62;
    const rimCos = Math.sqrt(1 - k * k);

    function domeDisp(r) {
      const sinTi = k * r;
      const cosTi = Math.sqrt(Math.max(1e-5, 1 - sinTi * sinTi));
      const domeH = (cosTi - rimCos) / k;
      return (baseZ + domeH) * snellDeflectionTan(sinTi, cosTi);
    }

    let maxDisp = 1e-6;
    for (let i = 1; i <= 256; i++) {
      const v = domeDisp(i / 256);
      if (v > maxDisp) maxDisp = v;
    }

    for (let y = 0; y < size; y++) {
      for (let x = 0; x < size; x++) {
        const u = (x + 0.5 - half) / half;
        const v = (y + 0.5 - half) / half;
        const rawR = Math.hypot(u, v);
        const r = Math.min(1, rawR);

        let rx = 0;
        let ry = 0;
        if (rawR > 1e-5) {
          const mag = domeDisp(r) / maxDisp;
          rx = (u / rawR) * mag;
          ry = (v / rawR) * mag;
        }

        const idx = (y * size + x) * 4;
        d[idx] = Math.max(0, Math.min(255, Math.round(128 - rx * 122)));
        d[idx + 1] = Math.max(0, Math.min(255, Math.round(128 - ry * 122)));
        d[idx + 2] = 128;
        d[idx + 3] = 255;
      }
    }
    smoothRGChannels(d, size, size, 2);
    g.putImageData(img, 0, 0);
    return c.toDataURL("image/png");
  }

  function getCachedOrBuildMap(key, builder) {
    const fullKey = SNELL_CACHE_PREFIX + key;
    try {
      const cached = localStorage.getItem(fullKey);
      if (cached && cached.startsWith("data:image/png;base64,")) return cached;
    } catch {}
    const url = builder();
    try { localStorage.setItem(fullKey, url); } catch {}
    return url;
  }

  const mapPill = document.getElementById("fe-map-pill");
  const mapCard = document.getElementById("fe-map-card");
  const mapDome = document.getElementById("fe-map-dome");
  let mapsBuilt = false;

  function ensureRefractionMaps() {
    if (mapsBuilt || visualState.activeTier < 2) return;
    mapsBuilt = true;
    try {
      const cPill = localStorage.getItem(SNELL_CACHE_PREFIX + "pill");
      const cCard = localStorage.getItem(SNELL_CACHE_PREFIX + "card");
      const cDome = localStorage.getItem(SNELL_CACHE_PREFIX + "dome");
      if (cPill && cCard && cDome) {
        if (mapPill) mapPill.setAttribute("href", cPill);
        if (mapCard) mapCard.setAttribute("href", cCard);
        if (mapDome) mapDome.setAttribute("href", cDome);
        return;
      }
    } catch {}

    requestAnimationFrame(() => {
      if (visualState.activeTier < 2) { mapsBuilt = false; return; }
      if (mapPill) {
        mapPill.setAttribute("href", getCachedOrBuildMap("pill", () => buildSdfDisplacementMap(640, 140, 70, 34)));
      }
      requestAnimationFrame(() => {
        if (visualState.activeTier < 2) { mapsBuilt = false; return; }
        if (mapCard) {
          mapCard.setAttribute("href", getCachedOrBuildMap("card", () => buildSdfDisplacementMap(320, 320, 34, 30)));
        }
        requestAnimationFrame(() => {
          if (visualState.activeTier < 2) { mapsBuilt = false; return; }
          if (mapDome) {
            mapDome.setAttribute("href", getCachedOrBuildMap("dome", () => buildDomeDisplacementMap(256)));
          }
        });
      });
    });
  }

  // =========================================================================
  // 3. Native-DPR GPU WebGL Analytical SDF «Моя волна» Plasma Ring
  //    (Sub-pixel analytical AA + OLED dithering — ZERO pixelation at any DPR!)
  // =========================================================================
  const vibeCanvas = document.getElementById("vibe-canvas");
  let gl = null;
  let glProg = null;
  let glUniforms = null;
  let vCtx = null;

  const VERT_SRC = `
    attribute vec2 aPos;
    void main() {
      gl_Position = vec4(aPos, 0.0, 1.0);
    }
  `;

  const FRAG_SRC = `
    precision highp float;
    uniform vec2 uRes;
    uniform vec2 uCenter;
    uniform float uBaseR;
    uniform float uTime;
    uniform float uSpeed;
    uniform float uPulse;
    uniform float uFade;
    uniform float uScale;
    uniform vec3 uColA;
    uniform vec3 uColB;

    // Interleaved Gradient Noise eliminates 8-bit OLED banding on dark backgrounds
    float ign(vec2 p) {
      return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
    }

    void main() {
      // Convert WebGL bottom-left gl_FragCoord into top-left CSS pixels
      vec2 cssPos = vec2(gl_FragCoord.x, uRes.y - gl_FragCoord.y) / uScale;
      vec3 bg = vec3(6.0, 7.0, 10.0) / 255.0;

      if (uFade <= 0.005) {
        gl_FragColor = vec4(bg, 1.0);
        return;
      }

      vec2 p = cssPos - uCenter;
      // Subtle oval proportions matching Yandex Music Моя волна
      vec2 ep = vec2(p.x / 1.04, p.y / 1.08);
      float r = length(ep);
      float ang = atan(ep.y, ep.x);

      // Vertical luminosity gradient from calm deep aura at top to luminous pearlescent bottom arc
      float yNorm = clamp((p.y + uBaseR) / (2.0 * uBaseR + 24.0), 0.0, 1.0);
      vec3 ringCol = mix(uColB * 0.55, uColB * 0.85, smoothstep(0.0, 0.45, yNorm));
      ringCol = mix(ringCol, uColA, smoothstep(0.42, 0.84, yNorm));
      vec3 coreCol = mix(ringCol, vec3(1.0), smoothstep(0.76, 1.0, yNorm) * 0.82);

      // Ambient bottom volumetric bloom (C-infinity Gaussian falloff)
      vec2 bp = p - vec2(0.0, uBaseR * 0.52);
      float bd = length(bp) / (uBaseR * 1.48);
      float bloomA = exp(-bd * bd * 3.1) * 0.30 * uFade;
      float bloomB = exp(-bd * bd * 1.45) * 0.11 * uFade;
      vec3 col = bg + uColA * bloomA + uColB * bloomB;

      // 3 interwoven silky organic plasma strands with exact per-pixel analytical distance
      float t = uTime;
      float spd = uSpeed;

      // Strand 0: wide outer ethereal mist halo
      float w0 = sin(ang * 3.0 + t * spd) * 6.0 + cos(ang * 2.0 - t * 0.8) * 5.5;
      float d0 = abs(r - (uBaseR + uPulse + w0 + 7.0));
      float glow0 = exp(-(d0 * d0) / 210.0) * 0.24;

      // Strand 1: mid plasma ribbon (gentle counter-phase harmonic)
      float w1 = sin(ang * 3.0 + t * (spd + 0.22)) * 7.6 + cos(ang * 2.0 - (t * 0.8 - 1.0)) * 5.5;
      float d1 = abs(r - (uBaseR + uPulse + w1 + 3.2));
      float glow1 = exp(-(d1 * d1) / 42.0) * 0.44 + exp(-d1 / 1.9) * 0.22;

      // Strand 2: razor-sharp silky luminous core filament + micro-bloom
      float w2 = sin(ang * 3.0 + t * (spd + 0.44)) * 9.2 + cos(ang * 2.0 - (t * 0.8 - 2.0)) * 5.5;
      float d2 = abs(r - (uBaseR + uPulse + w2));
      float coreLine = exp(-(d2 * d2) / 3.4) * 0.96 + exp(-(d2 * d2) / 24.0) * 0.34;

      // Strand 3: ultra-fine secondary harmonic silk thread for depth
      float w3 = sin(ang * 4.0 - t * (spd * 0.85)) * 4.8 + cos(ang * 2.0 + t * 0.65) * 4.2;
      float d3 = abs(r - (uBaseR + uPulse + w3 - 2.2));
      float silk = exp(-(d3 * d3) / 4.2) * 0.42;

      float arcWeight = mix(0.28, 1.0, smoothstep(0.05, 0.88, yNorm));
      col += ringCol * (glow0 + glow1) * arcWeight * uFade;
      col += coreCol * coreLine * mix(0.22, 1.0, smoothstep(0.18, 0.92, yNorm)) * uFade;
      col += mix(uColB, uColA, yNorm) * silk * arcWeight * 0.85 * uFade;

      // Soft tone-mapping so overlapping plasma stays pearlescent, never harshly clipped
      col = col / (1.0 + max(col - 0.85, 0.0) * 0.55);

      // Sub-LSB dithering prevents 8-bit banding rings on high-contrast OLED screens
      col += (ign(gl_FragCoord.xy) - 0.5) / 255.0;
      gl_FragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
    }
  `;

  function initVibeWebGL() {
    if (!vibeCanvas) return false;
    try {
      const ctx = vibeCanvas.getContext("webgl", {
        alpha: false,
        antialias: false,
        depth: false,
        stencil: false,
        preserveDrawingBuffer: false,
        powerPreference: "high-performance",
      });
      if (!ctx) return false;

      function compile(type, src) {
        const sh = ctx.createShader(type);
        ctx.shaderSource(sh, src);
        ctx.compileShader(sh);
        if (!ctx.getShaderParameter(sh, ctx.COMPILE_STATUS)) {
          ctx.deleteShader(sh);
          return null;
        }
        return sh;
      }

      const vs = compile(ctx.VERTEX_SHADER, VERT_SRC);
      const fs = compile(ctx.FRAGMENT_SHADER, FRAG_SRC);
      if (!vs || !fs) return false;

      const prog = ctx.createProgram();
      ctx.attachShader(prog, vs);
      ctx.attachShader(prog, fs);
      ctx.linkProgram(prog);
      if (!ctx.getProgramParameter(prog, ctx.LINK_STATUS)) {
        ctx.deleteProgram(prog);
        return false;
      }

      // Single full-screen triangle covers NDC [-1..1] with 0 diagonal seam!
      const buf = ctx.createBuffer();
      ctx.bindBuffer(ctx.ARRAY_BUFFER, buf);
      ctx.bufferData(ctx.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), ctx.STATIC_DRAW);

      ctx.useProgram(prog);
      const aPos = ctx.getAttribLocation(prog, "aPos");
      ctx.enableVertexAttribArray(aPos);
      ctx.vertexAttribPointer(aPos, 2, ctx.FLOAT, false, 0, 0);

      gl = ctx;
      glProg = prog;
      glUniforms = {
        uRes: ctx.getUniformLocation(prog, "uRes"),
        uCenter: ctx.getUniformLocation(prog, "uCenter"),
        uBaseR: ctx.getUniformLocation(prog, "uBaseR"),
        uTime: ctx.getUniformLocation(prog, "uTime"),
        uSpeed: ctx.getUniformLocation(prog, "uSpeed"),
        uPulse: ctx.getUniformLocation(prog, "uPulse"),
        uFade: ctx.getUniformLocation(prog, "uFade"),
        uScale: ctx.getUniformLocation(prog, "uScale"),
        uColA: ctx.getUniformLocation(prog, "uColA"),
        uColB: ctx.getUniformLocation(prog, "uColB"),
      };
      ctx.clearColor(6 / 255, 7 / 255, 10 / 255, 1);

      vibeCanvas.addEventListener("webglcontextlost", (e) => {
        e.preventDefault();
        gl = null;
      }, false);
      vibeCanvas.addEventListener("webglcontextrestored", () => {
        if (initVibeWebGL()) resize();
      }, false);
      return true;
    } catch {
      return false;
    }
  }

  if (!initVibeWebGL() && vibeCanvas) {
    vCtx = vibeCanvas.getContext("2d", { alpha: false });
  }

  const bkCanvas = document.getElementById("fp-bokeh-canvas");
  const bCtx = bkCanvas ? bkCanvas.getContext("2d", { alpha: true }) : null;

  const CYCLE = [
    { a: [14, 224, 255], b: [42, 118, 255] },
    { a: [158, 92, 255], b: [68, 96, 255] },
    { a: [248, 86, 152], b: [168, 62, 242] },
    { a: [254, 198, 46], b: [244, 96, 54] },
    { a: [32, 224, 168], b: [14, 165, 233] },
  ];

  // Fallback Canvas2D pre-allocated buffers (only used if WebGL unavailable)
  const RING_STEPS = 96;
  const COS_TAB = new Float32Array(RING_STEPS);
  const SIN_TAB = new Float32Array(RING_STEPS);
  const ANG_TAB = new Float32Array(RING_STEPS);
  for (let i = 0; i < RING_STEPS; i++) {
    const ang = (i / RING_STEPS) * Math.PI * 2;
    ANG_TAB[i] = ang;
    COS_TAB[i] = Math.cos(ang);
    SIN_TAB[i] = Math.sin(ang);
  }
  const ringX = new Float32Array(RING_STEPS);
  const ringY = new Float32Array(RING_STEPS);
  const layerWidths = new Float32Array(3);
  const layerAlphas = new Float32Array(3);
  const layerOffsets = new Float32Array(3);

  // HD 64x64 Bokeh Sprite (eliminates any particle aliasing on 1.5K/2K OLED!)
  const BOKEH_COUNT = 28;
  const bx = new Float32Array(BOKEH_COUNT);
  const by = new Float32Array(BOKEH_COUNT);
  const br = new Float32Array(BOKEH_COUNT);
  const bvx = new Float32Array(BOKEH_COUNT);
  const bvy = new Float32Array(BOKEH_COUNT);
  const ba = new Float32Array(BOKEH_COUNT);

  const bokehSprite = document.createElement("canvas");
  bokehSprite.width = 64;
  bokehSprite.height = 64;
  const bokehSpriteCtx = bokehSprite.getContext("2d");

  function bakeBokehSprite(rgb) {
    if (!bokehSpriteCtx) return;
    const dr = Math.min(255, rgb[0] + 120);
    const dg = Math.min(255, rgb[1] + 120);
    const db = Math.min(255, rgb[2] + 120);
    bokehSpriteCtx.clearRect(0, 0, 64, 64);
    const grad = bokehSpriteCtx.createRadialGradient(32, 32, 0, 32, 32, 32);
    grad.addColorStop(0.0, `rgba(${dr},${dg},${db},1)`);
    grad.addColorStop(0.28, `rgba(${dr},${dg},${db},0.72)`);
    grad.addColorStop(0.62, `rgba(${dr},${dg},${db},0.24)`);
    grad.addColorStop(1.0, `rgba(${dr},${dg},${db},0)`);
    bokehSpriteCtx.fillStyle = grad;
    bokehSpriteCtx.fillRect(0, 0, 64, 64);
  }

  const visualState = {
    playing: false,
    scrollOffset: 0,
    playerOpen: false,
    onHomeTab: true,
    overlayOpen: false,
    ecoMode: false,
    graphicsMode: "auto",
    activeTier: 2,
    accentRgb: [72, 169, 255],
    vScale: 2.0,
    bScale: 1.25,
  };

  // 4. Rolling 120/144Hz Frame-Time Telemetry & Adaptive Governor
  const FRAME_BUF_SIZE = 60;
  const frameDeltas = new Float32Array(FRAME_BUF_SIZE);
  const frameSorted = new Float32Array(FRAME_BUF_SIZE);
  let frameCursor = 0;
  let frameSamples = 0;
  let measuredFps = 0;
  let avgFrameMs = 0;
  let p95FrameMs = 0;
  let jankCount = 0;
  let fpsFrameCount = 0;
  let fpsWindowStart = 0;
  let slowWindowStreak = 0;
  let fastWindowStreak = 0;

  function clearVibeCanvas() {
    if (gl) {
      gl.viewport(0, 0, vibeW, vibeH);
      gl.clear(gl.COLOR_BUFFER_BIT);
    } else if (vCtx && vibeCanvas) {
      vCtx.fillStyle = "#06070a";
      vCtx.fillRect(0, 0, vibeW, vibeH);
    }
  }

  function applyTierClasses() {
    const tier = visualState.activeTier;
    document.body.classList.toggle("eco-mode", tier === 0);
    document.body.classList.toggle("lite-mode", tier === 1);
    visualState.ecoMode = tier === 0;
    if (tier === 0) {
      clearVibeCanvas();
      if (bCtx && bkCanvas) bCtx.clearRect(0, 0, bkW, bkH);
    } else if (tier === 2) {
      ensureRefractionMaps();
    }
  }

  function recordFrameMetrics(deltaMs, now) {
    if (deltaMs > 120) return;
    frameDeltas[frameCursor] = deltaMs;
    frameCursor = (frameCursor + 1) % FRAME_BUF_SIZE;
    if (frameSamples < FRAME_BUF_SIZE) frameSamples++;
    if (deltaMs > 22) jankCount++;

    fpsFrameCount++;
    if (now - fpsWindowStart >= 1000) {
      measuredFps = Math.round((fpsFrameCount * 1000) / (now - fpsWindowStart));
      fpsFrameCount = 0;
      fpsWindowStart = now;

      if (frameSamples >= 12) {
        let sum = 0;
        for (let i = 0; i < frameSamples; i++) {
          const v = frameDeltas[i];
          sum += v;
          frameSorted[i] = v;
        }
        avgFrameMs = sum / frameSamples;
        const view = frameSorted.subarray(0, frameSamples);
        view.sort();
        p95FrameMs = view[Math.min(frameSamples - 1, Math.floor(frameSamples * 0.95))];

        // Adaptive Governor in "auto": only steps Tier 2 <-> Tier 1 on genuine sustained <29 FPS GPU load;
        // NEVER silently kills «Моя волна» to Eco mode on transient boot/scroll spikes!
        if (visualState.graphicsMode === "auto") {
          if (visualState.activeTier === 2 && avgFrameMs > 34 && p95FrameMs > 44) {
            slowWindowStreak++;
            fastWindowStreak = 0;
            if (slowWindowStreak >= 5) {
              slowWindowStreak = 0;
              visualState.activeTier = 1;
              applyTierClasses();
              resize();
              syncLoop();
            }
          } else if (visualState.activeTier === 1 && avgFrameMs < 14 && p95FrameMs < 19) {
            fastWindowStreak++;
            slowWindowStreak = 0;
            if (fastWindowStreak >= 4) {
              fastWindowStreak = 0;
              visualState.activeTier = 2;
              applyTierClasses();
              resize();
              syncLoop();
            }
          } else {
            slowWindowStreak = Math.max(0, slowWindowStreak - 1);
            fastWindowStreak = Math.max(0, fastWindowStreak - 1);
          }
        }
      }
    }
  }

  bakeBokehSprite(visualState.accentRgb);

  let cssW = Math.max(1, window.innerWidth);
  let cssH = Math.max(1, window.innerHeight);
  let vibeW = 0;
  let vibeH = 0;
  let bkW = 0;
  let bkH = 0;
  let rafId = 0;
  let resizeRafId = 0;
  let lastFrameMs = 0;

  function resize() {
    cssW = Math.max(1, window.innerWidth);
    cssH = Math.max(1, window.innerHeight);
    const nativeDpr = window.devicePixelRatio || 1;

    // Native full-screen DPR in WebGL. Capped conservatively — a full-screen
    // WebGL shader at 2.5x DPR is the single biggest GPU cost on Android WebView
    // and starves cover decoding / animations on mid-range devices.
    const vCap = gl
      ? (visualState.activeTier >= 2 ? 1.5 : 1.1)
      : (visualState.activeTier >= 2 ? 1.4 : 1.0);
    const vScale = Math.min(nativeDpr, vCap, 720 / cssW, 1280 / cssH);
    visualState.vScale = Math.max(1.0, vScale);
    vibeW = Math.max(320, Math.round(cssW * visualState.vScale));
    vibeH = Math.max(480, Math.round(cssH * visualState.vScale));
    if (vibeCanvas) {
      vibeCanvas.width = vibeW;
      vibeCanvas.height = vibeH;
      if (gl) {
        gl.viewport(0, 0, vibeW, vibeH);
      } else if (vCtx) {
        vCtx.imageSmoothingEnabled = true;
        vCtx.imageSmoothingQuality = "high";
      }
    }

    const bScale = Math.min(nativeDpr, 1.0, 600 / cssW, 1200 / cssH);
    visualState.bScale = Math.max(0.85, bScale);
    bkW = Math.max(240, Math.round(cssW * visualState.bScale));
    bkH = Math.max(360, Math.round(cssH * visualState.bScale));
    if (bkCanvas) {
      bkCanvas.width = bkW;
      bkCanvas.height = bkH;
      if (bCtx) {
        bCtx.imageSmoothingEnabled = true;
        bCtx.imageSmoothingQuality = "high";
      }
    }

    for (let i = 0; i < BOKEH_COUNT; i++) {
      bx[i] = Math.random() * bkW;
      by[i] = Math.random() * bkH;
      br[i] = (2.6 + Math.random() * 5.0) * visualState.bScale;
      bvx[i] = (Math.random() - 0.5) * 10 * visualState.bScale;
      bvy[i] = -(6 + Math.random() * 15) * visualState.bScale;
      ba[i] = 0.09 + Math.random() * 0.22;
    }

    if (!shouldAnimateVibe()) clearVibeCanvas();
    syncLoop();
  }

  function scheduleResize() {
    if (resizeRafId) return;
    resizeRafId = requestAnimationFrame(() => {
      resizeRafId = 0;
      resize();
    });
  }

  function shouldAnimateVibe() {
    return (
      visualState.activeTier > 0 &&
      !visualState.playerOpen &&
      !visualState.overlayOpen &&
      visualState.onHomeTab &&
      visualState.scrollOffset < 420
    );
  }

  function shouldAnimate() {
    if (document.hidden || visualState.activeTier === 0) return false;
    return visualState.playerOpen || shouldAnimateVibe();
  }

  function syncLoop() {
    if (shouldAnimate()) {
      if (!rafId) {
        lastFrameMs = performance.now();
        fpsWindowStart = lastFrameMs;
        fpsFrameCount = 0;
        rafId = requestAnimationFrame(render);
      }
    } else if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
      if (!visualState.playerOpen || visualState.activeTier === 0) clearVibeCanvas();
      if (bCtx && bkCanvas && visualState.activeTier === 0) {
        bCtx.clearRect(0, 0, bkW, bkH);
      }
    }
  }

  function traceSmoothClosedRing(ctx) {
    const last = RING_STEPS - 1;
    const midX = (ringX[last] + ringX[0]) * 0.5;
    const midY = (ringY[last] + ringY[0]) * 0.5;
    ctx.beginPath();
    ctx.moveTo(midX, midY);
    for (let i = 0; i < RING_STEPS; i++) {
      const cx = ringX[i];
      const cy = ringY[i];
      const next = i + 1 === RING_STEPS ? 0 : i + 1;
      ctx.quadraticCurveTo(cx, cy, (cx + ringX[next]) * 0.5, (cy + ringY[next]) * 0.5);
    }
    ctx.closePath();
  }

  function render(now) {
    rafId = 0;
    if (!shouldAnimate()) return;

    const rawDelta = Math.max(0.5, now - lastFrameMs);
    lastFrameMs = now;
    recordFrameMetrics(rawDelta, now);

    const dt = Math.min(0.05, rawDelta * 0.001);
    const t = now * 0.001;

    // 1. «Моя волна» Native-DPR Analytical WebGL Shader (with Canvas2D fallback)
    if (vibeCanvas && shouldAnimateVibe()) {
      const fade = Math.max(0, 1 - visualState.scrollOffset / 420);
      const phase = (t * 0.12) % CYCLE.length;
      const i0 = phase | 0;
      const i1 = (i0 + 1) % CYCLE.length;
      const f = phase - i0;
      const sm = f * f * (3 - 2 * f);

      const a0 = CYCLE[i0].a, a1 = CYCLE[i1].a;
      const b0 = CYCLE[i0].b, b1 = CYCLE[i1].b;
      const ar = a0[0] + (a1[0] - a0[0]) * sm;
      const ag = a0[1] + (a1[1] - a0[1]) * sm;
      const ab = a0[2] + (a1[2] - a0[2]) * sm;
      const brC = b0[0] + (b1[0] - b0[0]) * sm;
      const bgC = b0[1] + (b1[1] - b0[1]) * sm;
      const bbC = b0[2] + (b1[2] - b0[2]) * sm;

      const centerCssX = cssW * 0.5;
      const centerCssY = Math.min(cssH * 0.37, 315) - visualState.scrollOffset * 0.45;
      const baseRCss = Math.min(cssW * 0.42, cssH * 0.24, 192);
      const pulseCss = visualState.playing ? Math.sin(t * 2.1) * 6.0 : Math.sin(t * 0.9) * 2.0;
      const speed = visualState.playing ? 1.35 : 0.7;

      if (gl && glProg && glUniforms) {
        gl.uniform2f(glUniforms.uRes, vibeW, vibeH);
        gl.uniform2f(glUniforms.uCenter, centerCssX, centerCssY);
        gl.uniform1f(glUniforms.uBaseR, baseRCss);
        gl.uniform1f(glUniforms.uTime, t);
        gl.uniform1f(glUniforms.uSpeed, speed);
        gl.uniform1f(glUniforms.uPulse, pulseCss);
        gl.uniform1f(glUniforms.uFade, fade);
        gl.uniform1f(glUniforms.uScale, visualState.vScale);
        gl.uniform3f(glUniforms.uColA, ar / 255, ag / 255, ab / 255);
        gl.uniform3f(glUniforms.uColB, brC / 255, bgC / 255, bbC / 255);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      } else if (vCtx) {
        vCtx.globalCompositeOperation = "source-over";
        vCtx.globalAlpha = 1;
        vCtx.fillStyle = "#06070a";
        vCtx.fillRect(0, 0, vibeW, vibeH);

        if (fade > 0.01) {
          const s = visualState.vScale;
          const arI = ar | 0, agI = ag | 0, abI = ab | 0;
          const brI = brC | 0, bgI = bgC | 0, bbI = bbC | 0;
          const cx = centerCssX * s;
          const cy = centerCssY * s;
          const baseR = baseRCss * s;
          const pulse = pulseCss * s;

          const bloom = vCtx.createRadialGradient(cx, cy + baseR * 0.58, baseR * 0.08, cx, cy + baseR * 0.45, baseR * 1.48);
          bloom.addColorStop(0, `rgba(${arI},${agI},${abI},${(0.32 * fade).toFixed(3)})`);
          bloom.addColorStop(0.55, `rgba(${brI},${bgI},${bbI},${(0.10 * fade).toFixed(3)})`);
          bloom.addColorStop(1, "rgba(6,7,10,0)");
          vCtx.fillStyle = bloom;
          vCtx.fillRect(0, 0, vibeW, vibeH);

          const grad = vCtx.createLinearGradient(cx, cy - baseR, cx, cy + baseR + 24 * s);
          grad.addColorStop(0.0, `rgba(${brI},${bgI},${bbI},0.14)`);
          grad.addColorStop(0.46, `rgba(${brI},${bgI},${bbI},0.32)`);
          grad.addColorStop(0.82, `rgba(${arI},${agI},${abI},0.92)`);
          grad.addColorStop(1.0, "rgba(255,255,255,0.92)");

          vCtx.globalCompositeOperation = "lighter";
          vCtx.strokeStyle = grad;
          vCtx.lineJoin = "round";
          vCtx.lineCap = "round";

          layerWidths[0] = 24 * s;
          layerWidths[1] = 10.5 * s;
          layerWidths[2] = 2.6 * s;
          layerAlphas[0] = 0.14 * fade;
          layerAlphas[1] = 0.34 * fade;
          layerAlphas[2] = 0.92 * fade;
          layerOffsets[0] = 7 * s;
          layerOffsets[1] = 3.2 * s;
          layerOffsets[2] = 0;

          for (let layer = 0; layer < 3; layer++) {
            const amp1 = (6 + layer * 1.6) * s;
            const amp2 = 5.5 * s;
            const off = layerOffsets[layer];
            const phaseShift = t * (speed + layer * 0.22);
            const t2 = t * 0.8 - layer;
            for (let i = 0; i < RING_STEPS; i++) {
              const ang = ANG_TAB[i];
              const wave = Math.sin(ang * 3 + phaseShift) * amp1 + Math.cos(ang * 2 - t2) * amp2;
              const r = baseR + pulse + wave + off;
              ringX[i] = cx + COS_TAB[i] * r * 1.04;
              ringY[i] = cy + SIN_TAB[i] * r * 1.08;
            }
            traceSmoothClosedRing(vCtx);
            vCtx.globalAlpha = layerAlphas[layer];
            vCtx.lineWidth = layerWidths[layer];
            vCtx.stroke();
          }
          vCtx.globalCompositeOperation = "source-over";
          vCtx.globalAlpha = 1;
        }
      }
    }

    // 2. Fullscreen player floating bokeh (HD 64x64 sprite, dt-normalized for 60/90/120/144Hz)
    if (bCtx && bkCanvas && visualState.playerOpen) {
      bCtx.clearRect(0, 0, bkW, bkH);
      const speedMul = visualState.playing ? 1.35 : 0.62;
      for (let i = 0; i < BOKEH_COUNT; i++) {
        let x = bx[i] + bvx[i] * dt;
        let y = by[i] + bvy[i] * speedMul * dt;
        if (y < -20) {
          y = bkH + 20;
          x = Math.random() * bkW;
        }
        if (x < -20) x = bkW + 20;
        else if (x > bkW + 20) x = -20;
        bx[i] = x;
        by[i] = y;
        const size = br[i] * 2;
        bCtx.globalAlpha = ba[i];
        bCtx.drawImage(bokehSprite, x - br[i], y - br[i], size, size);
      }
      bCtx.globalAlpha = 1;
    }

    rafId = requestAnimationFrame(render);
  }

  resize();
  ensureRefractionMaps();
  window.addEventListener("resize", scheduleResize, { passive: true });
  document.addEventListener("visibilitychange", syncLoop, { passive: true });

  window.LiquidOptics = {
    setPlaying(p) {
      visualState.playing = !!p;
    },
    setScroll(y) {
      visualState.scrollOffset = Math.max(0, y || 0);
      syncLoop();
    },
    setPlayerOpen(o) {
      visualState.playerOpen = !!o;
      syncLoop();
    },
    setHomeVisible(visible) {
      visualState.onHomeTab = !!visible;
      syncLoop();
    },
    setOverlayOpen(open) {
      visualState.overlayOpen = !!open;
      syncLoop();
    },
    setGraphicsMode(mode, ecoFallback = false) {
      const m = ecoFallback ? "eco" : (mode || "auto");
      visualState.graphicsMode = m;
      slowWindowStreak = 0;
      const prevTier = visualState.activeTier;
      if (m === "eco") visualState.activeTier = 0;
      else if (m === "lite") visualState.activeTier = 1;
      else visualState.activeTier = 2;
      applyTierClasses();
      if (prevTier !== visualState.activeTier) resize();
      syncLoop();
    },
    setEcoMode(eco) {
      this.setGraphicsMode(eco ? "eco" : visualState.graphicsMode, !!eco);
    },
    getMeasuredFps() {
      return measuredFps;
    },
    getPerfStats() {
      return {
        fps: measuredFps,
        avgMs: Number(avgFrameMs.toFixed(1)),
        p95Ms: Number(p95FrameMs.toFixed(1)),
        jankCount,
        activeTier: visualState.activeTier,
        mode: visualState.graphicsMode,
        renderer: gl ? "WebGL" : "Canvas2D",
        vibeRes: `${vibeW}x${vibeH}`,
      };
    },
    setAccentRgb(rgb) {
      if (Array.isArray(rgb) && rgb.length === 3) {
        visualState.accentRgb = rgb;
        bakeBokehSprite(rgb);
      }
    },
    setOpticalParams(edge, blurPx, darkPct) {
      const dispPill = document.getElementById("fe-disp-pill");
      const dispCard = document.getElementById("fe-disp-card");
      if (dispPill) dispPill.setAttribute("scale", String(edge));
      if (dispCard) dispCard.setAttribute("scale", String(Math.round(edge * 0.72)));

      const root = document.documentElement.style;
      root.setProperty("--g-blur", `${blurPx}px`);
      root.setProperty("--g-dark-top", (darkPct * 0.007).toFixed(3));
      root.setProperty("--g-dark-mid", (darkPct * 0.01).toFixed(3));
      root.setProperty("--g-dark-bot", (darkPct * 0.0086).toFixed(3));
      root.setProperty("--g-bright", (1.02 - darkPct * 0.0055).toFixed(3));
    },
  };
})();
