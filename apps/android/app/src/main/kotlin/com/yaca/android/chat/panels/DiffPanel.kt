package com.yaca.android.chat.panels

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.History
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.yaca.android.R
import com.yaca.core.client.ConnectionState
import com.yaca.core.feed.Feed
import com.yaca.core.feed.diffOf
import com.yaca.core.feed.factOf
import com.yaca.core.model.ChangeKind
import com.yaca.core.model.FileDiff
import com.yaca.core.model.FileFact

/**
 * Request the current file only when its tab is open so reviewing a diff needs no extra round trip.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DiffPanel(
    feed: Feed,
    path: String,
    connection: ConnectionState,
    onReadFile: suspend (String) -> Boolean,
    onOpenCheckpoints: () -> Unit,
    onClose: () -> Unit,
) {
    var showFile by rememberSaveable(path) { mutableStateOf(false) }
    val diff = diffOf(feed, path)
    val fact = factOf(feed, path)
    val added = diff?.added ?: fact?.added ?: 0
    val removed = diff?.removed ?: fact?.removed ?: 0
    val subtitle = diffSubtitle(fact, added, removed)

    Scaffold(
        topBar = {
            PanelTopBar(
                title = path,
                subtitle = subtitle,
                onClose = onClose,
                actions = {
                    IconButton(onClick = onOpenCheckpoints) {
                        Icon(Icons.Filled.History, contentDescription = stringResource(R.string.ckpt_title))
                    }
                },
            )
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            PrimaryTabRow(selectedTabIndex = if (showFile) 1 else 0) {
                Tab(selected = !showFile, onClick = { showFile = false }, text = {
                    Text(stringResource(R.string.diff_tab_changes))
                })
                Tab(selected = showFile, onClick = { showFile = true }, text = {
                    Text(stringResource(R.string.diff_tab_file))
                })
            }
            Box(Modifier.fillMaxSize()) {
                when {
                    showFile -> CurrentFile(feed, path, connection, onReadFile)
                    diff == null -> PanelMessage(stringResource(R.string.diff_none))
                    diff.hunks.isEmpty() -> PanelMessage(stringResource(R.string.diff_no_lines))
                    else -> DiffBody(diff)
                }
            }
        }
    }
}

/** What kind of change it was, and how many lines it added and removed: the panel's second line. */
@Composable
private fun diffSubtitle(fact: FileFact?, added: Int, removed: Int): String {
    val kind = when (fact?.kind) {
        null -> null
        ChangeKind.CREATED -> stringResource(R.string.change_created)
        ChangeKind.MODIFIED -> stringResource(R.string.change_modified)
        ChangeKind.DELETED -> stringResource(R.string.change_deleted)
        ChangeKind.MOVED -> stringResource(R.string.change_moved, fact?.movedFrom.orEmpty())
    }
    val counts = stringResource(R.string.panel_diff_counts, added, removed)
    return listOfNotNull(kind, counts).joinToString(" · ")
}

@Composable
private fun DiffBody(diff: FileDiff) {
    val items = remember(diff) { diffItems(diff) }
    val digits = remember(diff) { digitsOf(diff) }
    val longest = remember(items) { items.maxOf { it.chars } }
    // The gutter is as wide as the longest number and no wider: a column sized for five digits
    // would push a ten-line diff's text away from its edge.
    val numberWidth = codeWidth(digits)
    val gutter = numberWidth + 6.dp
    val contentWidth = gutter + gutter + codeWidth(longest + 2) + 16.dp

    CodeList(
        contentWidth = contentWidth,
        itemCount = items.size,
        note = if (diff.truncated) stringResource(R.string.diff_truncated) else null,
    ) { index ->
        when (val item = items[index]) {
            is DiffItem.Header -> HunkHeaderRow(item.hunk)
            is DiffItem.Code -> DiffLineRow(item.line, numberWidth)
        }
    }
}
