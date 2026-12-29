// Thử trang xem trên Chrome thật: lớp nét gốc phải khớp từng điểm ảnh với màn hình phát, và không bao giờ
// để mảnh cũ che hình đang chuyển động. Cần node, playwright, ffmpeg và Chrome.
//   cargo build --release && node thu/trang-xem.js target/release/CastManHinh
const { chromium } = require('playwright');
const { execFileSync, spawn } = require('child_process');
const fs = require('fs'), os = require('os'), path = require('path');

const W = 1920, H = 1080, FPS = 30;
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cast-')), at = n => path.join(dir, n);
const ffmpeg = (...a) => execFileSync('ffmpeg', ['-v', 'error', '-y', ...a]);
let failed = 0;
const check = (name, ok, more = '') => { console.log(ok ? 'ĐẠT ' : 'HỎNG', name, more); failed += !ok; };

(async () => {
  const browser = await chromium.launch({ channel: 'chrome', args: ['--autoplay-policy=no-user-gesture-required'] });
  const draw = await browser.newPage({ viewport: { width: W, height: H } });
  const line = 'Chữ nhỏ trên màn hình phải nét như bản gốc: 0123456789 iIlL1 {}[]();  ';
  await draw.setContent(`<body style="margin:0;background:linear-gradient(120deg,#fff,#cfe);font:14px/20px sans-serif;overflow:hidden;color:#123">${`<div>${line.repeat(5)}</div>`.repeat(54)}`);
  await draw.screenshot({ path: at('nen.png') });
  await draw.close();
  ffmpeg('-i', at('nen.png'), '-f', 'rawvideo', '-pix_fmt', 'rgb24', at('nen.rgb'));
  ffmpeg('-loop', '1', '-framerate', String(FPS), '-i', at('nen.png'), '-f', 'lavfi', '-i', `color=0xff8000:s=200x150:r=${FPS}`,
    // Biến n của overlay đếm từ 1.
    '-filter_complex', "[0][1]overlay=x='100+clip(n-1,60,120)*20-1200':y=300,scale=1280:720", '-frames:v', '240',
    '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-bf', '0', '-g', '240', '-b:v', '3M', '-x264-params', 'aud=1:repeat-headers=1', at('h.h264'));
  ffmpeg('-f', 'lavfi', '-i', 'sine=440:r=48000', '-t', '8', '-ac', '2', '-c:a', 'aac', '-b:a', '96k', at('t.aac'));
  const server = spawn(path.resolve(process.argv[2]), [at('h.h264'), at('t.aac'), String(FPS), '1280', '720', at('nen.rgb')], { stdio: ['ignore', 'pipe', 'inherit'] });
  const url = await new Promise(r => server.stdout.once('data', d => r(/http:\S+/.exec(d)[0])));
  try {
    const page = await browser.newPage({ viewport: { width: 1920, height: 1160 } });
    page.on('pageerror', e => check('không có lỗi JavaScript', false, e.message));
    await page.goto(url);
    await page.screenshot({ path: at('nhap-ma.png') });
    await page.fill('#pin', '111111');
    await page.click('#go');
    await page.waitForFunction(() => document.getElementById('why').textContent);
    check('mã sai thì báo lỗi', true, await page.textContent('#why'));
    await page.fill('#pin', '123 456');
    await page.click('#go');
    await page.waitForFunction(() => still.shown > 0);

    // So lớp nét gốc với chính khung video đang hiện, ở mỗi khung, trong hơn một vòng 8 giây.
    const sync = await page.evaluate(() => new Promise(done => {
      const c = new OffscreenCanvas(1920, 40), pen = c.getContext('2d', { willReadFrequently: true });
      const t0 = performance.now(), out = { frames: 0, stale: 0, moving: 0 };
      const step = () => {
        pen.drawImage(video, 0, 360 * 720 / 1080, 1280, 40 * 720 / 1080, 0, 0, 1920, 40);
        const v = pen.getImageData(0, 20, 1920, 1).data, s = still.pen.getImageData(0, 380, still.canvas.width, 1).data;
        const orange = (d, x) => d[x * 4] > 200 && d[x * 4 + 2] < 90;
        let bad = 0, hole = 0;
        for (let x = 8; x < 1912; x += 4) {
          if (!s[x * 4 + 3]) { hole++; continue; }
          // Bỏ qua sát mép ô vuông, nơi video 720p bị nhòe.
          if (orange(v, x) !== orange(s, x) && orange(v, x - 8) === orange(v, x + 8)) bad++;
        }
        out.frames++; out.stale += bad > 0; out.moving += hole > 0;
        if (performance.now() - t0 > 10000) done(out); else video.requestVideoFrameCallback(step);
      };
      video.requestVideoFrameCallback(step);
    }));
    check('mảnh cũ không che hình mới', sync.stale === 0 && sync.frames > 200, JSON.stringify(sync));

    await page.waitForFunction(() => still.all && still.tiles.size === still.all, null, { timeout: 12000 });
    const got = Buffer.from(await page.evaluate(() => {
      const d = still.pen.getImageData(0, 0, 1920, 1080).data;
      let s = '';
      for (let i = 0; i < d.length; i += 32768) s += String.fromCharCode(...d.subarray(i, i + 32768));
      return btoa(s);
    }), 'base64');
    const back = fs.readFileSync(at('nen.rgb'));
    let wrong = 0, box = 0;
    for (let i = 0; i < W * H; i++) {
      const same = [0, 1, 2].every(k => got[i * 4 + k] === back[i * 3 + k]);
      const orange = got[i * 4] === 255 && got[i * 4 + 1] === 128 && got[i * 4 + 2] === 0;
      if (orange) box++; else if (!same) wrong++;
    }
    check('mọi điểm ảnh giống hệt bản gốc', wrong === 0 && box === 200 * 150, `sai ${wrong} trên ${W * H}`);
    await page.waitForTimeout(1100);
    await page.screenshot({ path: at('dang-xem.png') });
    // So độ nét: vài dòng chữ ở lớp gốc và ở video.
    await page.screenshot({ path: at('net-goc.png'), clip: { x: 0, y: 700, width: 480, height: 120 } });
    await page.evaluate(() => { still.canvas.style.visibility = 'hidden'; });
    await page.screenshot({ path: at('chi-video.png'), clip: { x: 0, y: 700, width: 480, height: 120 } });
    await page.evaluate(() => { still.canvas.style.visibility = ''; });

    // Bộ nhớ: hình cũ phải được cắt bớt ở các khung đầy đủ mà không làm đứng hình.
    await page.waitForTimeout(14000);
    const kept = await page.evaluate(async () => {
      const a = video.currentTime;
      await new Promise(r => setTimeout(r, 1000));
      return { span: video.buffered.end(0) - video.buffered.start(0), moved: video.currentTime - a, ranges: video.buffered.length };
    });
    check('giữ ít hình cũ, vẫn chạy đều', kept.span < 13 && kept.moved > 0.8 && kept.ranges === 1, JSON.stringify(kept));
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.setViewportSize({ width: 900, height: 560 });
    await page.waitForTimeout(1100);
    await page.screenshot({ path: at('toi.png') });
    await page.click('#out');
    await page.screenshot({ path: at('ngat.png') });
  } finally {
    server.kill();
    await browser.close();
  }
  console.log('Ảnh ở', dir);
  process.exit(failed ? 1 : 0);
})().catch(e => { console.error(e); process.exit(1); });
