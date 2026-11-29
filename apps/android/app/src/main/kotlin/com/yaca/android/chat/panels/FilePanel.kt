package com.yaca.android.chat.panels

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.yaca.android.R
import com.yaca.android.ui.common.connectionLabel
import com.yaca.android.ui.theme.LocalCodeStyle
import com.yaca.core.client.ConnectionState
import com.yaca.core.feed.Feed
import com.yaca.core.model.ChangeKind
import com.yaca.core.model.DiffLine
import com.yaca.core.model.FileView
import com.yaca.core.model.LineKind
import com.yaca.core.model.ViewSegmentHunk
import com.yaca.core.model.ViewSegmentUnchanged

/** The standalone viewer opens from a read action and shares its content with the diff's file tab. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FilePanel(
    feed: Feed,
    path: String,
    connection: ConnectionState,
    onRequest: suspend (String) -> Boolean,
    onClose: () -> Unit,
) {
    Scaffold(topBar = { PanelTopBar(title = path, subtitle = null, onClose = onClose) }) { padding ->
        Box(Modifier.padding(padding).fillMaxSize()) {
            CurrentFile(feed, path, connection, onRequest)
        }
    }
}

@Composable
internal fun CurrentFile(
    feed: Feed,
    path: String,
    connection: ConnectionState,
    onRequest: suspend (String) -> Boolean,
) {
    val requestLatest by rememberUpdatedState(onRequest)
    val connected = connection is ConnectionState.Connected
    var failed by remember(path, feed.writes, connected) { mutableStateOf(false) }
    // Reconnects and writes can make the last file view stale even when its path still matches.
    LaunchedEffect(path, feed.writes, connected) {
        if (connected) failed = !requestLatest(path)
    }

    val slot = feed.fileView?.takeIf { it.path == path }
    val view = slot?.view
    val lines = remember(view) { view?.let { currentLines(it) }.orEmpty() }

    when {
        !connected -> PanelMessage(connectionLabel(connection))
        failed -> PanelMessage(stringResource(R.string.file_request_failed))
        slot == null -> PanelMessage(stringResource(R.string.file_loading))
        view == null -> PanelMessage(stringResource(R.string.file_unavailable))
        lines.isEmpty() -> PanelMessage(
            stringResource(
                if (view.fact?.kind == ChangeKind.DELETED) R.string.panel_file_deleted else R.string.file_empty,
            ),
        )
        else -> FileBody(lines, truncated = view.truncated)
    }
}

/** The file as it is now: every line of the new side, none of them marked; removed lines are gone. */
private fun currentLines(view: FileView): List<DiffLine> =
    view.segments
        .flatMap { segment ->
            when (segment) {
                is ViewSegmentHunk -> segment.hunk.lines
                is ViewSegmentUnchanged -> segment.lines
            }
        }
        .filter { it.kind != LineKind.DEL }

@Composable
private fun FileBody(lines: List<DiffLine>, truncated: Boolean) {
    val digits = remember(lines) {
        maxOf(1, (lines.maxOfOrNull { it.newLine ?: 0 } ?: 0).toString().length)
    }
    val longest = remember(lines) { lines.maxOf { it.text.length } }
    val numberWidth = codeWidth(digits)
    val contentWidth = numberWidth + 6.dp + codeWidth(longest) + 16.dp

    CodeList(
        contentWidth = contentWidth,
        itemCount = lines.size,
        note = if (truncated) stringResource(R.string.file_truncated) else null,
    ) { index ->
        val line = lines[index]
        FileLine(number = line.newLine ?: (index + 1), text = line.text, numberWidth = numberWidth)
    }
}

@Composable
private fun FileLine(number: Int, text: String, numberWidth: Dp) {
    Row(Modifier.fillMaxWidth()) {
        LineNumber(number, numberWidth)
        Text(
            text = text,
            style = LocalCodeStyle.current,
            color = MaterialTheme.colorScheme.onSurface,
            softWrap = false,
            modifier = Modifier.padding(start = 4.dp),
        )
    }
}
