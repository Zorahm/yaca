package com.yaca.core.model

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class ContractCheck(
    val command: String = "",
    val cwd: String? = null,
    val timeoutSecs: Long? = null,
)

@Serializable
data class TaskContract(
    val goal: String = "",
    val scope: List<String> = emptyList(),
    val never: List<String> = emptyList(),
    val constraints: List<String> = emptyList(),
    val checks: List<ContractCheck> = emptyList(),
    val criteria: List<String> = emptyList(),
)

@Serializable
enum class ContractCheckStatus {
    @SerialName("pending") PENDING,
    @SerialName("running") RUNNING,
    @SerialName("passed") PASSED,
    @SerialName("failed") FAILED,
    @SerialName("timedOut") TIMED_OUT,
    @SerialName("broken") BROKEN,
}

@Serializable
data class ContractCheckResult(
    val command: String,
    val status: ContractCheckStatus,
    val exitCode: Int? = null,
    val output: String? = null,
)

@Serializable
data class ContractState(
    val contract: TaskContract,
    val results: List<ContractCheckResult> = emptyList(),
)
