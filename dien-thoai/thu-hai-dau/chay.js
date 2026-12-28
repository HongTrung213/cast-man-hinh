// Chạy app Android thật trên máy ảo, nối với app máy tính thật (bản Linux), bấm như người dùng.
// Bluetooth được thay bằng TCP vì máy ảo không có sóng Bluetooth; mọi phần còn lại là thật.
const { chromium } = require('playwright-core');
const { spawn, execFileSync } = require('child_process');
const fs = require('fs');
const OUT = 'ket-qua';
fs.mkdirSync(OUT, { recursive: true });
const adb = (...a) => execFileSync('adb', a, { encoding: 'utf8', maxBuffer: 1 << 26, timeout: 60000 });
const sleep = ms => new Promise(r => setTimeout(r, ms));
let n = 0;
const phoneShot = name => fs.writeFileSync(`${OUT}/${++n}-dt-${name}.png`, execFileSync('adb', ['exec-out', 'screencap', '-p'], { maxBuffer: 1 << 26, timeout: 30000 }));

/** Tâm của phần tử có chữ khớp, hoặc null. */
function find(re) {
  let xml = '';
  try { adb('shell', 'uiautomator', 'dump', '/sdcard/ui.xml'); xml = adb('shell', 'cat', '/sdcard/ui.xml'); } catch { return null; }
  // App hệ thống của máy ảo hay bị treo lúc mới khởi động và hộp thoại của nó che mất app cần thử.
  if (/googlesdksetup isn(&apos;|')t responding/.test(xml) && !re.source.includes('Close app')) {
    const close = find(/^Close app$/);
    if (close) adb('shell', 'input', 'tap', ...close.map(String));
    return null;
  }
  for (const m of xml.matchAll(/<node [^>]*>/g)) {
    const text = /text="([^"]*)"/.exec(m[0])[1], b = /bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/.exec(m[0]);
    if (re.test(text.trim())) return [(+b[1] + +b[3]) >> 1, (+b[2] + +b[4]) >> 1];
  }
  return null;
}
async function until(what, f, ms = 40000) {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(400)) { const v = await f(); if (v) return v; }
  throw Error('không thấy: ' + what);
}
async function tap(re) { const p = await until(String(re), () => find(re)); adb('shell', 'input', 'tap', ...p.map(String)); await sleep(500); }

(async () => {
  setTimeout(() => { console.log('HỎNG quá 8 phút'); process.exit(1); }, 480000).unref();
  console.log('máy ảo đã sẵn sàng', new Date().toISOString());
  adb('install', '-r', '-g', process.argv[2]);
  adb('shell', 'settings', 'put', 'global', 'hide_error_dialogs', '1');
  adb('shell', 'settings', 'put', 'global', 'device_name', 'May_ao');
  const app = spawn(process.argv[3], ['du-lieu'], { stdio: ['ignore', 'pipe', 'inherit'] });
  const url = await new Promise(r => app.stdout.once('data', d => r(String(d).split('\n')[0])));
  const browser = await chromium.launch({ channel: 'chrome', args: ['--no-sandbox', '--autoplay-policy=no-user-gesture-required'] });
  const page = await browser.newPage({ viewport: { width: 1040, height: 760 } });
  page.on('console', m => console.log('trang:', m.text()));
  page.on('pageerror', e => console.log('trang lỗi:', e.message));
  const pcShot = name => page.screenshot({ path: `${OUT}/${++n}-pc-${name}.png` });
  const info = () => page.textContent('#info');
  /** Hình trên máy tính phải trùng ảnh chụp trên điện thoại, chứ không phải một khung cũ. */
  async function same(name) {
    let diff;
    for (let i = 0; i < 3; i++) {
      const shot = execFileSync('adb', ['exec-out', 'screencap', '-p'], { maxBuffer: 1 << 26, timeout: 30000 }).toString('base64');
      diff = await page.evaluate(async b64 => {
        const img = await createImageBitmap(await (await fetch('data:image/png;base64,' + b64)).blob());
        const small = src => { const c = new OffscreenCanvas(90, 90).getContext('2d'); c.drawImage(src, 0, 0, 90, 90); return c.getImageData(0, 9, 90, 81).data; };
        const a = small(img), b = small(document.querySelector('#canvas'));
        return a.reduce((n, v, i) => n + Math.abs(v - b[i]), 0) / a.length;
      }, shot);
      if (diff < 6) break;
      await sleep(1000);
    }
    console.log((diff < 6 ? 'ĐẠT' : 'HỎNG') + ` hình khớp điện thoại (${name}), lệch ${diff.toFixed(1)}/255`);
    if (diff >= 6) { await pcShot('lech-' + name); phoneShot('lech-' + name); process.exitCode = 1; }
  }
  try {
    await page.goto(url);
    adb('shell', 'am', 'start', '-n', 'vn.castmanhinh.dienthoai/.MainActivity');
    await until('app', () => find(/^Chưa kết nối$/));
    phoneShot('mo-app');
    await tap(/^Nối$/);
    await page.click('button:text-is("Cho phép")', { timeout: 30000 });
    await until('nối', () => find(/^Đã nối với/));
    phoneShot('da-noi');
    console.log('ĐẠT ghép nối');

    // Chưa mở đường Wi-Fi nên lượt đầu đi hết qua "Bluetooth".
    await tap(/^Chiếu màn hình$/);
    phoneShot('xin-phep');
    await tap(/^(Start now|Start|Share screen|Start sharing)$/i);
    await page.waitForSelector('#canvas:not([hidden])', { timeout: 30000 });
    await sleep(2500);
    await pcShot('bluetooth');
    await same('bluetooth');
    console.log('ĐẠT chiếu qua Bluetooth:', await info());

    adb('forward', 'tcp:8730', 'tcp:8730');
    await page.waitForFunction(() => document.querySelector('#status').textContent.includes('Wi-Fi'), null, { timeout: 30000 });
    adb('shell', 'am', 'start', '-a', 'android.settings.SETTINGS');
    for (let i = 0; i < 6; i++) { adb('shell', 'input', 'swipe', '300', '900', '300', i % 2 ? '1300' : '300', '300'); }
    await sleep(5000);
    await pcShot('wifi');
    await same('wifi');
    // Vuốt dồn dập cho đường truyền nghẽn, rồi dừng.
    for (let i = 0; i < 25; i++) adb('shell', 'input', 'swipe', '300', '900', '300', i % 2 ? '1500' : '300', '80');
    await sleep(2500);
    await same('sau khi vuot nhanh');
    const wifi = await info();
    if (!/Wi-Fi/.test(wifi)) throw Error('chưa sang Wi-Fi: ' + wifi);
    console.log('ĐẠT chuyển sang Wi-Fi giữa chừng:', wifi);

    adb('shell', 'settings', 'put', 'system', 'accelerometer_rotation', '0');
    adb('shell', 'settings', 'put', 'system', 'user_rotation', '1');
    await page.waitForFunction(() => canvas.width > canvas.height, null, { timeout: 15000 });
    await sleep(4000);
    await pcShot('xoay-ngang');
    await same('xoay ngang');
    adb('shell', 'settings', 'put', 'system', 'user_rotation', '0');
    await page.waitForFunction(() => canvas.width < canvas.height, null, { timeout: 15000 });
    console.log('ĐẠT xoay màn hình');

    // Trang mở lại khi màn hình điện thoại đứng yên vẫn phải có hình.
    await sleep(3000);
    await page.reload();
    await page.waitForSelector('#canvas:not([hidden])', { timeout: 10000 });
    console.log('ĐẠT mở lại cửa sổ');

    // ---- Điều khiển ----
    await page.waitForSelector('text=Đang chỉ xem', { timeout: 5000 });
    adb('shell', 'settings', 'put', 'secure', 'enabled_accessibility_services', 'vn.castmanhinh.dienthoai/vn.castmanhinh.dienthoai.ControlService');
    adb('shell', 'settings', 'put', 'secure', 'accessibility_enabled', '1');
    // uiautomator tạm ngắt mọi dịch vụ trợ năng, nên sau mỗi lần dò chữ phải chờ quyền trở lại.
    const ready = async () => { await sleep(1500); await page.waitForFunction(() => state.control, null, { timeout: 20000 }); };
    const focus = () => /mCurrentFocus=.*?([\w.]+\/[\w.$]+)/.exec(adb('shell', 'dumpsys', 'window'))?.[1] || '';
    const [W, H] = /(\d+)x(\d+)\s*$/.exec(adb('shell', 'wm', 'size')).slice(1).map(Number);
    const place = async ([x, y]) => { const b = await page.locator('#canvas').boundingBox(); return [b.x + b.width * x / W, b.y + b.height * y / H]; };
    const click = async (p, o) => page.mouse.click(...await place(p), { delay: 60, ...o });
    await page.evaluate(() => { window.got = 0; window.drawn = 0; const v = video, d = paint.drawImage.bind(paint); video = x => { got++; v(x); }; paint.drawImage = (...a) => { drawn++; d(...a); }; });
    const count = async name => console.log('số khung', name, await page.evaluate(() => `nhận ${got}, vẽ ${drawn}`), adb('shell', 'date', '+%T').trim());
    const picture = async () => { await sleep(1500); return page.evaluate(() => { const c = new OffscreenCanvas(90, 90).getContext('2d'); c.drawImage(canvas, 0, 0, 90, 90); return [...c.getImageData(0, 9, 90, 81).data]; }); };
    const moved = (a, b) => a.reduce((n, v, i) => n + Math.abs(v - b[i]), 0) / a.length;
    await ready();
    adb('shell', 'am', 'start', '-S', '-W', '-a', 'android.settings.SETTINGS');
    await sleep(2000);
    const row = await until('mục Cài đặt', () => find(/^Network &(amp;)? internet$/));
    await ready();
    const first = focus();
    await click(row);
    await until('bấm chuột mở được mục', () => focus() && focus() !== first, 8000);
    console.log('ĐẠT bấm chuột:', first, '->', focus());
    await sleep(1000);
    await click(row, { button: 'right' });
    await until('chuột phải quay lại', () => focus() === first, 8000);
    console.log('ĐẠT chuột phải quay lại');
    await count('trước khi cuộn');
    // Cuộn xuống rồi lên nhiều lượt: hình trên máy tính phải đổi theo và khớp điện thoại.
    const look = () => page.evaluate(() => { const c = new OffscreenCanvas(90, 90).getContext('2d'); c.drawImage(canvas, 0, 0, 90, 90); return [...c.getImageData(0, 9, 90, 81).data]; });
    await page.mouse.move(...await place([W / 2, H * 0.5]));
    for (let turn = 0; turn < 6; turn++) {
      const from = await look(), began = Date.now();
      const clock = adb('shell', 'date', '+%T.%3N').trim();
      const sent = Date.now();
      for (let i = 0; i < 6; i++) { await page.mouse.wheel(0, turn % 2 ? -60 : 60); await sleep(30); }
      let took = -1;
      while (Date.now() - sent < 8000) if (moved(from, await look()) > 2) { took = Date.now() - sent; break; } else await sleep(50);
      console.log(`số lượt cuộn ${turn + 1}: hình đổi sau ${took} ms, giờ điện thoại ${clock}, lệnh date mất ${sent - began} ms`);
      await count('lượt ' + (turn + 1));
      if (took < 0) { phoneShot('cuon-dung'); await pcShot('cuon-dung'); }
      await sleep(1000);
      await same('cuon ' + (turn + 1));
      if (took < 0) throw Error('cuộn mà hình không đổi');
    }
    const b = await look();
    await page.mouse.move(...await place([W / 2, H * 0.8]));
    await page.mouse.down();
    await page.mouse.move(...await place([W / 2, H * 0.4]), { steps: 15 });
    await page.mouse.up();
    const c = await picture();
    await count('sau khi kéo');
    phoneShot('sau-keo');
    if (moved(b, c) < 2) throw Error(`kéo ${moved(b, c)}`);
    await pcShot('dieu-khien');
    console.log(`ĐẠT con lăn và kéo chuột, hình đổi ${moved(b, c).toFixed(1)}`);
    adb('shell', 'am', 'start', '-W', '-n', 'vn.castmanhinh.dienthoai/.TrialActivity');
    const plain = await until('ô thường', () => find(/^thường$/));
    await ready();
    await click(plain);
    await sleep(3000);
    await page.keyboard.type('Tieng');
    for (let i = 0; i < 3; i++) await page.keyboard.press('Backspace');
    await page.keyboard.insertText('ếng Việt');
    await page.keyboard.press('ArrowLeft');
    await page.keyboard.press('ArrowLeft');
    await page.keyboard.insertText('XY');
    await page.keyboard.press('ArrowLeft');
    await page.keyboard.press('Delete');
    await sleep(2000);
    await pcShot('go-chu');
    await same('dang go chu');
    await until('chữ đã gõ', () => find(/^Tiếng ViXệt$/), 15000);
    console.log('ĐẠT gõ tiếng Việt, xóa lùi, mũi tên');
    await ready();
    const sdk = +adb('shell', 'getprop', 'ro.build.version.sdk');
    if (sdk >= 30) { // Android 10 không cho dịch vụ trợ năng bấm Enter ở ô một dòng
      await click(plain); // quyền bị ngắt lúc dò chữ nên ô nhận phím đã mất con trỏ
      await sleep(1000);
      await page.keyboard.press('Enter');
      await sleep(2000); // dò chữ ngay thì quyền trợ năng bị ngắt trước khi phím tới nơi
      await until('Enter', () => find(/^thường=Tiếng ViXệt$/), 10000);
      console.log('ĐẠT phím Enter');
      await ready();
    }
    if (sdk >= 33) {
      adb('shell', 'am', 'start', '-W', '-f', '0x18000000', '-n', 'vn.castmanhinh.dienthoai/.TrialActivity', '--ez', 'mat', 'true');
      const secret = await until('ô mật khẩu', () => find(/^mật khẩu$/));
      await ready();
      await click(secret);
      await sleep(2000);
      await page.keyboard.type('bi mat 1');
      await page.keyboard.press('Enter');
      await sleep(2000); // dò chữ ngay thì quyền trợ năng bị ngắt trước khi phím tới nơi
      await until('mật khẩu', () => find(/^mật khẩu=bi mat 1$/), 10000);
      console.log('ĐẠT gõ mật khẩu');
      await ready();
    }
    await page.click('text=Trang chủ');
    await until('về trang chủ', () => /launcher/i.test(focus()), 8000);
    console.log('ĐẠT nút Trang chủ');

    const big = Buffer.alloc(30e6, 'du lieu thu ');
    await page.setInputFiles('#chooser', { name: 'Ảnh thử.bin', mimeType: 'application/octet-stream', buffer: big });
    await until('tệp tới điện thoại', () => adb('shell', 'ls -l "/sdcard/Download/Từ máy tính/" 2>/dev/null || true').includes('30000000'));
    const uri = 'content://media/external/downloads/' + /_id=(\d+)/.exec(adb('shell', 'content query --uri content://media/external/downloads --projection _id:_size --where "_size=30000000"'))[1];
    await page.waitForSelector('text=/^Gửi tới May_ao/', { timeout: 20000 });
    adb('shell', 'am', 'start', '-n', 'vn.castmanhinh.dienthoai/.ShareActivity', '-a', 'android.intent.action.SEND', '-t', 'application/octet-stream', '--eu', 'android.intent.extra.STREAM', uri);
    await page.waitForSelector('text=/^Nhận từ May_ao/', { timeout: 30000 });
    const back = fs.readdirSync('du-lieu/nhan');
    if (back.length !== 1 || !fs.readFileSync('du-lieu/nhan/' + back[0]).equals(big)) throw Error('tệp về không khớp: ' + back);
    await pcShot('tep');
    console.log('ĐẠT gửi tệp hai chiều, 30 MB khớp từng byte:', back[0]);

    // Dừng từ máy tính, bật tiếng, chiếu lại.
    await page.click('[data-tab=watch]');
    await page.click('#stop');
    await page.waitForSelector('#canvas', { state: 'hidden', timeout: 5000 });
    adb('shell', 'am', 'start', '-n', 'vn.castmanhinh.dienthoai/.MainActivity');
    await until('đã dừng', () => find(/^Chiếu màn hình$/));
    phoneShot('sau-khi-dung');
    await tap(/^Cài đặt$/);
    phoneShot('cai-dat');
    await tap(/^Chiếu cả tiếng/);
    await tap(/^Tệp$/);
    phoneShot('tep');
    await tap(/^Kết nối$/);
    await tap(/^Chiếu màn hình$/);
    await tap(/^(Start now|Start|Share screen|Start sharing)$/i);
    await page.waitForFunction(() => sound && sound.next > 0, null, { timeout: 20000 });
    console.log('ĐẠT có luồng tiếng');

    // Ngắt rồi nối lại: không phải hỏi lần hai.
    await tap(/^Ngắt kết nối$/);
    await page.waitForFunction(() => !state.devices[0].way, null, { timeout: 20000 });
    await tap(/^Nối$/);
    await until('nối lại', () => find(/^Đã nối với/));
    if (await page.locator('button:text-is("Cho phép")').count()) throw Error('hỏi lại lần hai');
    console.log('ĐẠT nối lại không cần hỏi');
    // Quên từ máy tính thì điện thoại biết.
    await page.click('[data-tab=devices]');
    await page.click('button:text-is("Quên")');
    await page.click('dialog button:text-is("Quên")');
    await until('bị quên', () => find(/^Máy tính đã xóa điện thoại này/));
    phoneShot('bi-quen');
    console.log('ĐẠT quên thiết bị');
  } catch (e) {
    console.log('HỎNG', e.message);
    await pcShot('hong').catch(() => {});
    try { phoneShot('hong'); } catch {}
    try { adb('shell', 'uiautomator', 'dump', '/sdcard/u.xml'); console.log('số chữ trên điện thoại:', [...adb('shell', 'cat', '/sdcard/u.xml').matchAll(/ text="([^"]+)"/g)].map(m => m[1]).join(' | ')); } catch {}
    process.exitCode = 1;
  }
  fs.writeFileSync(`${OUT}/logcat.txt`, adb('logcat', '-d', '-v', 'time', '*:W', 'cast:V'));
  console.log(adb('logcat', '-d', '-v', 'time', '-s', 'cast').split('\n').slice(-150).map(l => 'nhật ký ' + l).join('\n'));
  // Ghép mọi ảnh thành một tấm và in ra nhật ký, phòng khi không lưu được artifact.
  const sheet = await browser.newPage({ viewport: { width: 1600, height: 900 } });
  await sheet.setContent('<body style="margin:0;display:flex;flex-wrap:wrap;gap:6px;background:#555">' + fs.readdirSync(OUT).filter(f => f.endsWith('.png'))
    .sort((a, b) => parseInt(a) - parseInt(b)).map(f => `<img style="height:440px" src="data:image/png;base64,${fs.readFileSync(`${OUT}/${f}`, 'base64')}">`).join(''));
  const jpg = (await sheet.screenshot({ type: 'jpeg', quality: 60, fullPage: true })).toString('base64');
  for (let i = 0; i < jpg.length; i += 4000) console.log('ANH:' + jpg.slice(i, i + 4000));
  await browser.close();
  app.kill();
})();
