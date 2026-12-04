package com.transfile.oneplus

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

data class UploadProgress(
    val isUploading: Boolean,
    val percent: Int,
    val label: String,
    val ok: Boolean? = null,
    val doneMessage: String? = null
)

object UploadState {
    private val _progress = MutableStateFlow<UploadProgress?>(null)
    val progress: StateFlow<UploadProgress?> = _progress

    fun update(state: UploadProgress) {
        _progress.value = state
    }

    fun clear() {
        _progress.value = null
    }
}
