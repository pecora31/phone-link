package com.transfile.oneplus

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import android.util.Size
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.recyclerview.widget.RecyclerView
import com.transfile.oneplus.databinding.ItemAddTileBinding
import com.transfile.oneplus.databinding.ItemSelectedTileBinding
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class PickedItem(
    val uri: Uri,
    val name: String,
    val sizeBytes: Long,
    val mimeType: String?,
    val kind: Kind
) {
    enum class Kind { IMAGE, VIDEO, FILE }

    companion object {
        fun fromUri(ctx: Context, uri: Uri): PickedItem {
            var name = "file"
            var size = -1L
            val mime = ctx.contentResolver.getType(uri)

            ctx.contentResolver.query(uri, null, null, null, null)?.use { c ->
                val nameIdx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                val sizeIdx = c.getColumnIndex(OpenableColumns.SIZE)
                if (c.moveToFirst()) {
                    if (nameIdx >= 0) c.getString(nameIdx)?.let { if (it.isNotBlank()) name = it }
                    if (sizeIdx >= 0 && !c.isNull(sizeIdx)) size = c.getLong(sizeIdx)
                }
            }

            val lower = name.lowercase()
            val kind = when {
                mime?.startsWith("image/") == true ||
                    lower.endsWith(".jpg") || lower.endsWith(".jpeg") ||
                    lower.endsWith(".png") || lower.endsWith(".webp") || lower.endsWith(".gif") -> Kind.IMAGE
                mime?.startsWith("video/") == true ||
                    lower.endsWith(".mp4") || lower.endsWith(".mov") ||
                    lower.endsWith(".mkv") || lower.endsWith(".webm") -> Kind.VIDEO
                else -> Kind.FILE
            }
            return PickedItem(uri, name, size, mime, kind)
        }
    }
}

class SelectedMediaAdapter(
    private val scope: CoroutineScope,
    private val onRemove: (Int) -> Unit,
    private val onAddMore: () -> Unit
) : RecyclerView.Adapter<RecyclerView.ViewHolder>() {

    private val items = mutableListOf<PickedItem>()
    private val thumbCache = mutableMapOf<Uri, Bitmap>()

    fun submitList(newItems: List<PickedItem>) {
        items.clear()
        items.addAll(newItems)
        notifyDataSetChanged()
    }

    override fun getItemCount(): Int = if (items.isEmpty()) 0 else items.size + 1

    override fun getItemViewType(position: Int): Int =
        if (position < items.size) TYPE_ITEM else TYPE_ADD

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): RecyclerView.ViewHolder {
        val inflater = LayoutInflater.from(parent.context)
        return if (viewType == TYPE_ITEM) {
            ItemVH(ItemSelectedTileBinding.inflate(inflater, parent, false))
        } else {
            AddVH(ItemAddTileBinding.inflate(inflater, parent, false))
        }
    }

    override fun onBindViewHolder(holder: RecyclerView.ViewHolder, position: Int) {
        if (holder is AddVH) {
            holder.binding.addCard.setOnClickListener { onAddMore() }
            return
        }
        val itemVH = holder as ItemVH
        val item = items[position]
        val b = itemVH.binding

        b.txtSize.text = formatSize(item.sizeBytes)
        b.txtSize.visibility = if (item.sizeBytes >= 0) View.VISIBLE else View.GONE
        b.btnRemove.setOnClickListener {
            @Suppress("DEPRECATION")
            val pos = itemVH.adapterPosition
            if (pos != RecyclerView.NO_POSITION && pos < items.size) {
                onRemove(pos)
            }
        }

        if (item.kind == PickedItem.Kind.FILE) {
            b.imgThumb.visibility = View.GONE
            b.imgPlay.visibility = View.GONE
            b.filePlaceholder.visibility = View.VISIBLE
            b.txtFileName.text = item.name
        } else {
            b.filePlaceholder.visibility = View.GONE
            b.imgThumb.visibility = View.VISIBLE
            b.imgPlay.visibility = if (item.kind == PickedItem.Kind.VIDEO) View.VISIBLE else View.GONE

            val cached = thumbCache[item.uri]
            if (cached != null) {
                b.imgThumb.setImageBitmap(cached)
            } else {
                b.imgThumb.setImageDrawable(null)
                b.imgThumb.tag = item.uri
                val ctx = b.root.context.applicationContext
                scope.launch {
                    val bmp = withContext(Dispatchers.IO) { loadThumb(ctx, item) }
                    if (bmp != null) {
                        thumbCache[item.uri] = bmp
                        if (b.imgThumb.tag == item.uri) {
                            b.imgThumb.setImageBitmap(bmp)
                        }
                    } else if (b.imgThumb.tag == item.uri) {
                        b.imgThumb.visibility = View.GONE
                        b.imgPlay.visibility = View.GONE
                        b.filePlaceholder.visibility = View.VISIBLE
                        b.txtFileName.text = item.name
                    }
                }
            }
        }
    }

    private fun loadThumb(ctx: Context, item: PickedItem): Bitmap? {
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                ctx.contentResolver.loadThumbnail(item.uri, Size(240, 240), null)
            } else if (item.kind == PickedItem.Kind.IMAGE) {
                val opts = BitmapFactory.Options().apply { inSampleSize = 4 }
                ctx.contentResolver.openInputStream(item.uri)?.use {
                    BitmapFactory.decodeStream(it, null, opts)
                }
            } else {
                val mmr = MediaMetadataRetriever()
                try {
                    mmr.setDataSource(ctx, item.uri)
                    mmr.getFrameAtTime(0)
                } finally {
                    mmr.release()
                }
            }
        } catch (_: Exception) {
            null
        }
    }

    private fun formatSize(bytes: Long): String {
        if (bytes < 0) return ""
        if (bytes < 1024) return "$bytes B"
        val kb = bytes / 1024.0
        if (kb < 1024) return "${kb.toInt()} KB"
        val mb = kb / 1024.0
        return if (mb < 10) String.format("%.1f MB", mb) else "${mb.toInt()} MB"
    }

    class ItemVH(val binding: ItemSelectedTileBinding) : RecyclerView.ViewHolder(binding.root)
    class AddVH(val binding: ItemAddTileBinding) : RecyclerView.ViewHolder(binding.root)

    companion object {
        private const val TYPE_ITEM = 0
        private const val TYPE_ADD = 1
    }
}
