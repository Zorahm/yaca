package com.yaca.core.feed

import com.yaca.core.model.AgentEventFileSent
import com.yaca.core.model.AgentEventToolCallPreparing
import com.yaca.core.model.AgentEventTurnFinished
import com.yaca.core.model.DeliveryId
import com.yaca.core.model.SentFile
import com.yaca.core.model.StopReason
import com.yaca.core.model.TurnId
import com.yaca.core.protocol.YacaJson
import com.yaca.core.protocol.decodeAgentEventOrNull
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

class FeedDesktopParityTest {
    private fun preview() = assertIs<AgentEventToolCallPreparing>(
        decodeAgentEventOrNull(
            YacaJson.parseToJsonElement(
                """{"type":"toolCallPreparing","turnId":"t1","callId":"edit","tool":"Edit","input":{}}""",
            ),
        ),
    )

    @Test
    fun previewUpdatesAndExecutionKeepTheSameRow() {
        val initial = runFeed(preview())
        val original = assertIs<FeedBlock.Actions>(initial.blocks.single())
        assertTrue(original.rows.single().preparing)

        val updated = reduceAll(initial, listOf(preview().copy(target = "src/a.kt"), wrote("b1", "I found the file.")))
        val update = assertIs<FeedBlock.Actions>(updated.blocks.first())
        assertEquals("src/a.kt", update.rows.single().target)
        assertTrue(update.rows.single().preparing)

        val start = assertNotNull(decodeAgentEventOrNull(YacaJson.parseToJsonElement(
            """{"type":"toolCallStarted","turnId":"t1","callId":"edit","tool":"Edit","target":"src/a.kt","input":{"path":"src/a.kt"}}""",
        )))
        val running = reduceAll(updated, listOf(start))
        val action = assertIs<FeedBlock.Actions>(running.blocks.first())
        assertEquals(original.key, action.key)
        assertFalse(action.rows.single().preparing)
        assertEquals(ActionState.RUNNING, action.rows.single().state)
        assertEquals(2, running.blocks.size)
    }

    @Test
    fun anUnstartedPreviewStopsWhenTheTurnEnds() {
        val feed = runFeed(preview(), AgentEventTurnFinished(TurnId("t1"), StopReason.END_TURN))
        val row = assertIs<FeedBlock.Actions>(feed.blocks.single()).rows.single()
        assertFalse(row.preparing)
        assertEquals(ActionState.FAILED, row.state)
    }

    @Test
    fun sentFileKeepsItsDeliveryMetadataInTheFoldedFeed() {
        val file = SentFile(
            id = DeliveryId("delivery"),
            name = "report.pdf",
            title = "Report",
            caption = "Final version",
            mime = "application/pdf",
            size = 4096L,
            sha256 = "a".repeat(64),
            renderType = "pdf",
        )
        val feed = runFeed(AgentEventFileSent(file))
        val card = assertIs<FeedBlock.Delivery>(fold(feed.blocks).single())
        assertEquals(file, card.file)
    }
}
