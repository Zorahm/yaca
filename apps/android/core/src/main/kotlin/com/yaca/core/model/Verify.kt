@file:OptIn(ExperimentalSerializationApi::class)

package com.yaca.core.model

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonClassDiscriminator

@Serializable
enum class VerifyStatus {
    @SerialName("PASSED")
    PASSED,
    @SerialName("FAILED")
    FAILED,
    @SerialName("BLOCKED_ENV")
    BLOCKED_ENV,
    @SerialName("ABORTED")
    ABORTED,
}

@Serializable
data class VerifyCheckItem(
    val name: String,
    val category: String,
    val passed: Boolean,
    val detail: String? = null,
)

@Serializable
enum class VerifyArtifactKind {
    @SerialName("screenshot")
    SCREENSHOT,
    @SerialName("som")
    SOM,
    @SerialName("contact_sheet")
    CONTACT_SHEET,
    @SerialName("before_after_diff")
    BEFORE_AFTER_DIFF,
}

@Serializable
data class VerifyArtifact(
    val id: String,
    val kind: VerifyArtifactKind,
    val label: String,
    val path: String,
    val route: String? = null,
    val diffPercent: Float? = null,
)

@Serializable
data class VerifyReport(
    @SerialName("session_id")
    val sessionId: String,
    val status: VerifyStatus,
    @SerialName("rounds_used")
    val roundsUsed: Int,
    @SerialName("duration_ms")
    val durationMs: Long,
    val checks: List<VerifyCheckItem> = emptyList(),
    @SerialName("watchdog_errors")
    val watchdogErrors: List<String> = emptyList(),
    @SerialName("egress_blocked")
    val egressBlocked: List<String> = emptyList(),
    val artifacts: List<VerifyArtifact> = emptyList(),
    @SerialName("pr_markdown_summary")
    val prMarkdownSummary: String = "",
)

@Serializable
data class RemoteDbFinding(
    val key: String,
    val scheme: String,
    val host: String,
    val file: String,
)

@Serializable
@JsonClassDiscriminator("type")
sealed interface VerifyPromptKind {
    @Serializable
    @SerialName("remote_db_uri")
    data class RemoteDbUri(val findings: List<RemoteDbFinding>) : VerifyPromptKind

    @Serializable
    @SerialName("browser_download")
    data class BrowserDownload(
        val platform: String,
        @SerialName("estimated_mb")
        val estimatedMb: Int,
    ) : VerifyPromptKind
}

@Serializable
data class VerifyPromptRequest(
    val id: RequestId,
    val kind: VerifyPromptKind,
)

@Serializable
enum class VerifyDbDecision {
    @SerialName("allow")
    ALLOW,
    @SerialName("shadow")
    SHADOW,
    @SerialName("abort")
    ABORT,
}

@Serializable
@JsonClassDiscriminator("type")
sealed interface VerifyPromptReply {
    @Serializable
    @SerialName("remote_db")
    data class RemoteDb(val decision: VerifyDbDecision) : VerifyPromptReply

    @Serializable
    @SerialName("browser_download")
    data class BrowserDownload(val allow: Boolean) : VerifyPromptReply
}

@Serializable
@SerialName("verifyStatusChanged")
data class AgentEventVerifyStatusChanged(
    val active: Boolean,
    val sessionId: String? = null,
    val round: Int,
    val maxRounds: Int,
    val strict: Boolean,
) : AgentEvent

@Serializable
@SerialName("verifyPromptRequested")
data class AgentEventVerifyPromptRequested(
    val request: VerifyPromptRequest,
) : AgentEvent

@Serializable
@SerialName("verifyPromptResolved")
data class AgentEventVerifyPromptResolved(
    val requestId: RequestId,
) : AgentEvent

@Serializable
@SerialName("verifyReportReady")
data class AgentEventVerifyReportReady(
    val report: VerifyReport,
) : AgentEvent
