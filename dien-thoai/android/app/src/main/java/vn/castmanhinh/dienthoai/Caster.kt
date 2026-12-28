package vn.castmanhinh.dienthoai

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Point
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Log
import android.view.Display
import android.view.Surface
import java.nio.ByteBuffer
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Chụp màn hình, nén bằng chip H.264 của điện thoại rồi đẩy vào đường nối.
 *
 * Máy tính báo lại từng khung đã nhận, nhờ đó biết hình đang trễ bao nhiêu. Trễ nhiều thì tạm ngừng
 * nén và hạ bitrate, chứ không để hình dồn lại trong đường truyền.
 */
class Caster(
    private val context: Context,
    private val projection: MediaProjection,
    private val quality: Quality,
    private val sound: Boolean,
    private val link: () -> Link?,
    private val ended: () -> Unit,
) {
    private val thread = HandlerThread("cast").apply { start() }
    private val handler = Handler(thread.looper)
    private val displays = context.getSystemService(DisplayManager::class.java)
    private var display: VirtualDisplay? = null
    private var codec: MediaCodec? = null
    private var surface: Surface? = null
    private var header = ByteArray(0)
    private var source = Point()
    private var current: Link? = null
    @Volatile private var running = true
    @Volatile private var soundConfig: ByteArray? = null
    private var lastPts = 0L

    // Điều tiết theo độ trễ. Chỉ đụng tới trên luồng "cast".
    private val flying = ArrayDeque<Long>()
    private var target = 0
    private var bitrate = 0
    private var paused = false
    private var slowedAt = 0L
    private var stale = false
    private var resumedAt = 0L

    // Bộ nén của máy yếu cũng dồn khung: tuổi của khung vừa ra, so với lúc bộ nén chạy kịp nhất.
    private var age = 0L
    private var youngest = Long.MAX_VALUE
    private var outAt = 0L
    private var behind = 0
    private var behindAt = 0L
    private var lighter = 0

    private fun trace(what: String) { if (BuildConfig.DEBUG) Log.d("cast", what) }
    private fun nowUs() = SystemClock.elapsedRealtimeNanos() / 1000

    private val watcher = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(id: Int) {}
        override fun onDisplayRemoved(id: Int) {}
        override fun onDisplayChanged(id: Int) {
            if (id == Display.DEFAULT_DISPLAY && running && screen() != source) restart()
        }
    }

    fun start() {
        projection.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() = ended()
        }, handler)
        handler.post {
            restart()
            if (running) {
                displays.registerDisplayListener(watcher, handler)
                handler.postDelayed(::steer, 100)
            }
        }
        if (sound) Thread(::captureSound, "tieng").start()
    }

    /** Vừa có đường nối mới, hoặc vừa đổi giữa Bluetooth và Wi-Fi. */
    fun linkChanged() {
        handler.post { if (running && link() !== current) restart() }
    }

    fun seen(pts: Long) {
        handler.post { while (flying.isNotEmpty() && flying.first() <= pts) flying.removeFirst() }
    }

    fun stop() {
        if (!running) return
        running = false
        displays.unregisterDisplayListener(watcher)
        handler.post {
            releaseCodec()
            display?.release()
            runCatching { projection.stop() }
            thread.quitSafely()
        }
    }

    fun screen() = Point().also {
        @Suppress("DEPRECATION")
        displays.getDisplay(Display.DEFAULT_DISPLAY)?.getRealSize(it)
    }

    private fun releaseCodec() {
        codec?.let {
            runCatching { it.stop() }
            it.release()
        }
        codec = null
        surface?.release()
        surface = null
        flying.clear()
        paused = false
        stale = false
        youngest = Long.MAX_VALUE
        outAt = 0
    }

    /** Dựng lại bộ nén theo hướng xoay và đường truyền hiện tại. */
    private fun restart() {
        display?.surface = null
        releaseCodec()
        val to = link()
        current = to
        if (to == null) return
        to.json("""{"t":"cast","control":${ControlService.running != null}}""")
        soundConfig?.let { to.media(it) }
        source = screen()
        // Bluetooth chỉ tải được khoảng 1-2 Mbps nên hình nhỏ và ít khung hơn.
        val side = (if (to.wifi) quality.side else 480) * (4 - lighter) / 4
        val fps = (if (to.wifi) quality.fps else 15) * (4 - lighter) / 4
        target = if (to.wifi) quality.bitrate else 900_000
        bitrate = if (to.wifi) target else 600_000
        for (shrink in listOf(1.0, 0.75, 0.5)) {
            if (runCatching { open((side * shrink).toInt(), fps) }.onFailure { Log.w("cast", "không mở được bộ nén", it) }.isSuccess) return
            releaseCodec()
        }
        ended()
    }

    private fun open(side: Int, fps: Int) {
        val c = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        codec = c
        val caps = c.codecInfo.getCapabilitiesForType(MediaFormat.MIMETYPE_VIDEO_AVC)
        val scale = min(1.0, side.toDouble() / min(source.x, source.y))
        fun fit(n: Int, step: Int) = max(1, (n * scale / max(2, step)).roundToInt()) * max(2, step)
        val w = fit(source.x, caps.videoCapabilities!!.widthAlignment)
        val h = fit(source.y, caps.videoCapabilities!!.heightAlignment)
        val steady = caps.encoderCapabilities!!.isBitrateModeSupported(MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR)
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, fps.toFloat())
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 10)
            setInteger(MediaFormat.KEY_BITRATE_MODE,
                if (steady) MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR else MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR)
            setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            setInteger(MediaFormat.KEY_LATENCY, 1)
            // Màn hình đứng yên thì nén lại khung cuối vài lần cho chữ rõ dần.
            setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000)
        }
        c.setCallback(object : MediaCodec.Callback() {
            override fun onInputBufferAvailable(c: MediaCodec, i: Int) {}
            override fun onOutputFormatChanged(c: MediaCodec, f: MediaFormat) {}
            override fun onError(c: MediaCodec, e: MediaCodec.CodecException) {
                Log.w("cast", "bộ nén hỏng", e)
                if (c === codec && running) handler.postDelayed({ if (c === codec && running) restart() }, 500)
            }
            override fun onOutputBufferAvailable(c: MediaCodec, i: Int, info: MediaCodec.BufferInfo) {
                if (c === codec) output(c, i, info)
            }
        }, handler)
        c.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        val s = c.createInputSurface()
        surface = s
        c.start()
        val dpi = context.resources.displayMetrics.densityDpi
        // Android 14 trở lên chỉ cho tạo màn hình ảo một lần cho mỗi lượt xin phép, nên về sau chỉ đổi cỡ.
        display?.apply { resize(w, h, dpi); surface = s }
            ?: run { display = projection.createVirtualDisplay("cast", w, h, dpi, DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, s, null, handler) }
    }

    private fun output(c: MediaCodec, i: Int, info: MediaCodec.BufferInfo) {
        val b = c.getOutputBuffer(i)
        val data = ByteArray(info.size)
        b?.position(info.offset)
        b?.get(data)
        c.releaseOutputBuffer(i, false)
        if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) { header = data; return }
        if (data.isEmpty()) return
        val key = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
        // SPS và PPS đi kèm mọi khung đầy đủ, để cửa sổ mở sau giải mã được ngay.
        val head = if (key && !startsWithSps(data)) header else ByteArray(0)
        val pts = max(nowUs(), lastPts + 1)
        lastPts = pts
        val packet = ByteBuffer.allocate(10 + head.size + data.size).put(VIDEO.toByte()).put(if (key) 1 else 0).putLong(pts).put(head).put(data)
        current?.media(packet.array())
        flying.addLast(pts)
        age = System.nanoTime() / 1_000_000 - info.presentationTimeUs / 1000
        youngest = min(youngest, age)
        outAt = nowUs()
    }

    private fun startsWithSps(d: ByteArray): Boolean {
        val at = if (d.size > 4 && d[2].toInt() == 1) 3 else 4
        return d.size > at && d[at].toInt() and 31 == 7
    }

    private fun set(key: String, value: Int) = runCatching { codec?.setParameters(Bundle().apply { putInt(key, value) }) }

    /** Mười lần mỗi giây: so khung cũ nhất chưa tới nơi với mức trễ cho phép. */
    private fun steer() {
        if (!running) return
        val now = nowUs()
        val sending = flying.firstOrNull()?.let { (now - it) / 1000 } ?: 0
        // Lâu không ra khung nào nghĩa là bộ nén đã hết việc.
        val encoding = if (now - outAt < 300_000) age - youngest else 0
        val late = max(sending, encoding)
        val limit = if (current?.wifi == true) 350 else 800
        if (late > limit) {
            if (!paused) {
                set(MediaCodec.PARAMETER_KEY_SUSPEND, 1)
                trace("tạm ngừng, đường truyền trễ $sending ms, bộ nén trễ $encoding ms, $bitrate bps")
                if (encoding > limit) {
                    behind = if (now - behindAt < 10_000_000) behind + 1 else 1
                    behindAt = now
                }
            }
            paused = true
            if (behind >= 3 && lighter < 2) {
                // Hụt hơi nhiều lần liền: máy này không kham nổi, chuyển sang hình nhỏ và ít khung hơn.
                behind = 0
                lighter++
                trace("giảm cỡ hình, mức $lighter")
                restart()
            } else if (sending > limit && now - slowedAt > 1_000_000) {
                bitrate = max(target / 6, bitrate * 7 / 10)
                set(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, bitrate)
                slowedAt = now
            }
        } else if (paused && late < limit / 3) {
            paused = false
            set(MediaCodec.PARAMETER_KEY_SUSPEND, 0)
            resumedAt = now
            trace("chạy lại")
            stale = true
        } else if (stale && !paused && now - resumedAt > 300_000) {
            // Khung bị bỏ lúc tạm ngừng có thể là khung cuối, và bộ nén chỉ lặp lại khung cũ hơn.
            // Gỡ rồi gắn lại surface buộc Android vẽ lại nguyên màn hình.
            stale = false
            trace("vẽ lại")
            surface?.let { s -> display?.apply { surface = null; surface = s } }
        } else if (!paused && bitrate < target && now - slowedAt > 3_000_000) {
            bitrate = min(target, bitrate * 115 / 100)
            set(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, bitrate)
            slowedAt = now
        }
        handler.postDelayed(::steer, 100)
    }

    // ---- Tiếng ----

    /** Tiếng của app khác. App nào cấm thu (Spotify, cuộc gọi...) thì chỉ im lặng. */
    @SuppressLint("MissingPermission") // Người gọi chỉ bật `sound` khi đã được cấp quyền.
    private fun captureSound() {
        val rate = 48_000
        var record: AudioRecord? = null
        var encoder: MediaCodec? = null
        try {
            val config = AudioPlaybackCaptureConfiguration.Builder(projection)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                .build()
            val pcm = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate)
                .setChannelMask(AudioFormat.CHANNEL_IN_STEREO).build()
            record = AudioRecord.Builder().setAudioFormat(pcm).setBufferSizeInBytes(rate / 5 * 4).setAudioPlaybackCaptureConfig(config).build()
            encoder = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC).apply {
                configure(MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, rate, 2).apply {
                    setInteger(MediaFormat.KEY_BIT_RATE, 96_000)
                    setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
                    setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 4096)
                }, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                start()
            }
            record.startRecording()
            val buffer = ByteArray(4096)
            val info = MediaCodec.BufferInfo()
            while (running) {
                val n = record.read(buffer, 0, buffer.size)
                if (n < 0) break
                val i = encoder.dequeueInputBuffer(20_000)
                if (i >= 0) {
                    encoder.getInputBuffer(i)!!.put(buffer, 0, n)
                    encoder.queueInputBuffer(i, 0, n, nowUs(), 0)
                }
                while (true) {
                    val o = encoder.dequeueOutputBuffer(info, 0)
                    if (o < 0) break
                    val data = ByteArray(info.size)
                    encoder.getOutputBuffer(o)!!.apply { position(info.offset) }.get(data)
                    encoder.releaseOutputBuffer(o, false)
                    val config = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
                    val packet = ByteBuffer.allocate(9 + data.size).put(AUDIO.toByte()).putLong(if (config) -1 else info.presentationTimeUs).put(data).array()
                    if (config) soundConfig = packet
                    val to = link() ?: continue
                    if (config || to.mediaWaiting < 20) to.media(packet)
                }
            }
        } catch (e: Exception) {
            Log.w("cast", "không thu được tiếng", e)
        } finally {
            runCatching { record?.release() }
            runCatching { encoder?.release() }
        }
    }
}
