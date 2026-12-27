package vn.castmanhinh.dienthoai

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException

class WireTest {
    private fun seal(key: Byte = 1) = Seal(ByteArray(32) { key }, "pc", ByteArray(16) { 2 }, ByteArray(16) { 3 })

    /** Cùng mẫu số với bài thử `known_vector` trong link.rs. */
    @Test fun matchesThePcApp() =
        assertEquals("76d22052cf1c576d0040e8b992c3a415c54ee43470", seal().seal(byteArrayOf(1) + "chao".toByteArray()).hex())

    @Test fun roundTripThenRejectsReplay() {
        val out = ByteArrayOutputStream()
        PacketWriter(out).apply { seal = seal() }.apply { send(byteArrayOf(4, 5)); send(ByteArray(70_000) { 6 }) }
        val r = PacketReader(ByteArrayInputStream(out.toByteArray())).apply { seal = seal() }
        assertArrayEquals(byteArrayOf(4, 5), r.next())
        assertEquals(70_000, r.next().size)
        val replay = PacketReader(ByteArrayInputStream(out.toByteArray())).apply { seal = seal().apply { seal(byteArrayOf(0)) } }
        assertEquals("sai khóa", runCatching { replay.next() }.exceptionOrNull()?.message)
    }

    @Test(expected = IOException::class) fun wrongKey() {
        val out = ByteArrayOutputStream()
        PacketWriter(out).apply { seal = seal() }.send(byteArrayOf(1))
        PacketReader(ByteArrayInputStream(out.toByteArray())).apply { seal = seal(9) }.next()
    }

    @Test fun hexBothWays() {
        assertArrayEquals(byteArrayOf(0, -1, 16), "00ff10".unhex())
        assertEquals(null, "0g".unhex())
    }
}
