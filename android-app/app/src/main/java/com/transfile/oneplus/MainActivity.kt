package com.transfile.oneplus

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.text.Editable
import android.text.TextWatcher
import android.view.View
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.recyclerview.widget.GridLayoutManager
import com.google.android.material.button.MaterialButton
import com.transfile.oneplus.databinding.ActivityMainBinding
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class MainActivity : AppCompatActivity() {

    private lateinit var binding: ActivityMainBinding
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private var fileTarget: String = "clipboard"
    private var textTarget: String = "clipboard"
    private val pickedItems = mutableListOf<PickedItem>()
    private lateinit var adapter: SelectedMediaAdapter

    private val filePickerLauncher = registerForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments()
    ) { uris: List<Uri> ->
        if (uris.isEmpty()) return@registerForActivityResult
        var added = 0
        for (uri in uris) {
            if (pickedItems.none { it.uri == uri }) {
                pickedItems.add(PickedItem.fromUri(this, uri))
                added++
            }
        }
        if (added > 0) {
            renderPickedState()
        }
    }

    private val notifPermLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { _ -> }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)

        requestNotificationPermissionIfNeeded()

        adapter = SelectedMediaAdapter(
            scope = scope,
            onRemove = { idx ->
                if (idx in pickedItems.indices) {
                    pickedItems.removeAt(idx)
                    renderPickedState()
                }
            },
            onAddMore = { openPicker() }
        )

        binding.recyclerFiles.layoutManager = GridLayoutManager(this, 3)
        binding.recyclerFiles.adapter = adapter

        binding.btnSettings.setOnClickListener {
            startActivity(Intent(this, SettingsActivity::class.java))
        }

        binding.fileSegClip.setOnClickListener { setFileTarget("clipboard") }
        binding.fileSegFolder.setOnClickListener { setFileTarget("folder") }

        binding.textSegClip.setOnClickListener { setTextTarget("clipboard") }
        binding.textSegFolder.setOnClickListener { setTextTarget("folder") }

        binding.pickZone.setOnClickListener { openPicker() }

        binding.btnSendFiles.setOnClickListener { sendPickedFiles() }

        binding.edtText.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                updatePrimaryBtn(binding.btnSendText, !s.isNullOrBlank())
            }
        })

        binding.btnSendText.setOnClickListener { sendText() }

        observeUploadProgress()
        renderPickedState()
        updatePrimaryBtn(binding.btnSendText, false)
        syncStatus()
    }

    override fun onResume() {
        super.onResume()
        syncStatus()
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun openPicker() {
        filePickerLauncher.launch(arrayOf("*/*"))
    }

    private fun setFileTarget(target: String) {
        fileTarget = target
        updateSegment(binding.fileSegClip, binding.fileSegFolder, target == "clipboard")
    }

    private fun setTextTarget(target: String) {
        textTarget = target
        updateSegment(binding.textSegClip, binding.textSegFolder, target == "clipboard")
    }

    private fun updateSegment(first: MaterialButton, second: MaterialButton, firstActive: Boolean) {
        val activeBg = ColorStateList.valueOf(Color.parseColor("#222222"))
        val inactiveBg = ColorStateList.valueOf(Color.TRANSPARENT)
        val activeText = Color.WHITE
        val inactiveText = Color.parseColor("#888888")

        first.backgroundTintList = if (firstActive) activeBg else inactiveBg
        first.setTextColor(if (firstActive) activeText else inactiveText)

        second.backgroundTintList = if (!firstActive) activeBg else inactiveBg
        second.setTextColor(if (!firstActive) activeText else inactiveText)
    }

    private fun updatePrimaryBtn(btn: MaterialButton, enabled: Boolean) {
        btn.isEnabled = enabled
        if (enabled) {
            btn.backgroundTintList = ColorStateList.valueOf(Color.WHITE)
            btn.setTextColor(Color.BLACK)
        } else {
            btn.backgroundTintList = ColorStateList.valueOf(Color.parseColor("#1C1C1C"))
            btn.setTextColor(Color.parseColor("#52525B"))
        }
    }

    private fun renderPickedState() {
        val hasFiles = pickedItems.isNotEmpty()
        binding.pickZone.visibility = if (hasFiles) View.GONE else View.VISIBLE
        binding.selectedBox.visibility = if (hasFiles) View.VISIBLE else View.GONE
        adapter.submitList(pickedItems)
        updatePrimaryBtn(binding.btnSendFiles, hasFiles)
    }

    private fun sendPickedFiles() {
        if (pickedItems.isEmpty()) return
        if (!ensureConfigured()) return

        val uris = ArrayList(pickedItems.map { it.uri })
        val svcIntent = Intent(this, UploadService::class.java).apply {
            putExtra(UploadService.EXTRA_TARGET, fileTarget)
            putParcelableArrayListExtra(UploadService.EXTRA_URIS, uris)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        ContextCompat.startForegroundService(this, svcIntent)
    }

    private fun sendText() {
        if (!ensureConfigured()) return
        val text = binding.edtText.text?.toString().orEmpty()
        if (text.isBlank()) return

        updatePrimaryBtn(binding.btnSendText, false)
        scope.launch {
            val outcome = withContext(Dispatchers.IO) {
                TransFileClient.sendText(this@MainActivity, text, textTarget)
            }
            Toast.makeText(this@MainActivity, outcome.message, Toast.LENGTH_SHORT).show()
            if (outcome.ok) {
                binding.edtText.setText("")
            } else {
                updatePrimaryBtn(binding.btnSendText, true)
            }
        }
    }

    private fun observeUploadProgress() {
        scope.launch {
            UploadState.progress.collectLatest { state ->
                if (state == null) {
                    binding.progressWrap.visibility = View.GONE
                    return@collectLatest
                }
                binding.progressWrap.visibility = View.VISIBLE
                binding.txtProgLabel.text = state.label
                binding.txtProgPct.text = "${state.percent}%"
                binding.progressBar.progress = state.percent

                if (!state.isUploading && state.ok != null) {
                    if (state.ok) {
                        pickedItems.clear()
                        renderPickedState()
                    }
                    state.doneMessage?.let {
                        Toast.makeText(this@MainActivity, it, Toast.LENGTH_SHORT).show()
                    }
                }
            }
        }
    }

    private fun syncStatus() {
        val configured = Prefs.isConfigured(this)
        binding.statusDot.visibility = if (configured) View.VISIBLE else View.GONE
        binding.txtStatus.text = if (configured) {
            Prefs.getPcName(this)
        } else {
            "Not connected"
        }
    }

    private fun ensureConfigured(): Boolean {
        if (Prefs.isConfigured(this)) return true
        Toast.makeText(this, "Pair with PC in Settings first", Toast.LENGTH_LONG).show()
        startActivity(Intent(this, SettingsActivity::class.java))
        return false
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED
            ) {
                notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }
}
