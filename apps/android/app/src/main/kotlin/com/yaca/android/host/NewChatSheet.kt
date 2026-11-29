@file:OptIn(ExperimentalMaterial3Api::class)

package com.yaca.android.host

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.yaca.android.R
import com.yaca.android.chat.composer.ModelChoices
import com.yaca.android.ui.common.CenteredProgress
import com.yaca.android.ui.common.MutedText
import com.yaca.android.ui.common.projectShortName
import com.yaca.core.model.ModelInfo

/**
 * Ask for the model before opening the session because a model switch within a chat keeps its provider.
 */
@Composable
fun NewChatSheet(
    projects: ProjectsState,
    opening: Boolean,
    loadModels: suspend () -> List<ModelInfo>?,
    onOpen: (String, ModelInfo?) -> Unit,
    onDismiss: () -> Unit,
) {
    var project by rememberSaveable { mutableStateOf<String?>(null) }
    ModalBottomSheet(onDismissRequest = {
        if (!opening) {
            if (project == null) onDismiss() else project = null
        }
    }) {
        Column(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 24.dp)) {
            val selected = project
            if (selected != null) {
                NewChatModels(
                    project = selected,
                    opening = opening,
                    loadModels = loadModels,
                    onBack = { project = null },
                    onPick = { onOpen(selected, it) },
                )
            } else {
                Text(stringResource(R.string.host_pick_project), style = MaterialTheme.typography.titleMedium)
                when (projects) {
                    ProjectsState.Loading -> CenteredProgress()
                    ProjectsState.Unavailable -> MutedText(stringResource(R.string.host_projects_unavailable))
                    is ProjectsState.Loaded -> if (projects.projects.isEmpty()) {
                        MutedText(stringResource(R.string.host_no_projects))
                    } else {
                        Column(Modifier.verticalScroll(rememberScrollState())) {
                            projects.projects.forEach { candidate ->
                                ProjectPickRow(
                                    project = candidate,
                                    enabled = !opening,
                                    onClick = { project = candidate },
                                )
                            }
                        }
                    }
                }
            }
            if (opening) {
                Text(
                    text = stringResource(R.string.host_opening),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 12.dp),
                )
                LinearProgressIndicator(modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
            }
        }
    }
}

@Composable
private fun NewChatModels(
    project: String,
    opening: Boolean,
    loadModels: suspend () -> List<ModelInfo>?,
    onBack: () -> Unit,
    onPick: (ModelInfo?) -> Unit,
) {
    var models by remember(project) { mutableStateOf<List<ModelInfo>?>(null) }
    var loading by remember(project) { mutableStateOf(true) }
    LaunchedEffect(project) {
        models = loadModels()
        loading = false
    }
    Text(projectShortName(project), style = MaterialTheme.typography.titleMedium)
    Row {
        TextButton(onClick = onBack, enabled = !opening) {
            Text(stringResource(R.string.action_back))
        }
        TextButton(onClick = { onPick(null) }, enabled = !opening) {
            Text(stringResource(R.string.host_project_defaults))
        }
    }
    val available = models
    when {
        loading -> CenteredProgress()
        available == null -> MutedText(stringResource(R.string.host_models_unavailable))
        else -> ModelChoices(available, onPick = onPick, enabled = !opening)
    }
}

@Composable
private fun ProjectPickRow(project: String, enabled: Boolean, onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, onClick = onClick)
            .padding(vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Filled.Folder, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Column(Modifier.padding(start = 12.dp)) {
            Text(
                text = projectShortName(project),
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = project,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
