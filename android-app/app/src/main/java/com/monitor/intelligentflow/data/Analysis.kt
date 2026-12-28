package com.monitor.intelligentflow.data

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.Base64
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

internal data class AnalysisFilter(
    val directory: Boolean = false, val day: Int = 0, val page: Int = 0,
    val profile: Long? = null, val expanded: Long? = null, val detail: Int = 0
) {
    fun request(known: Set<Long>) = JSONObject().put("action","list").put("day",day).put("page",page)
        .put("profile", profile).put("expanded",expanded).put("detail",detail).put("directory",directory)
        .put("known", JSONArray(if (directory) emptyList<Long>() else known.toList()))
}

internal data class AnalysisRow(val fields: JSONObject, val photo: Bitmap?)
internal data class AnalysisData(val meta: JSONObject, val entries: List<AnalysisRow>)

internal suspend fun MonitorApiService.readAnalysis(filter: AnalysisFilter, old: List<AnalysisRow>): AnalysisData =
    withContext(Dispatchers.Default) {
        val cache = old.filter { it.photo != null && it.fields.has("start") }.associate { it.fields.getLong("id") to it.photo }
        val meta = analysis(filter.request(cache.keys))
        val entries = meta.getJSONArray("rows")
        meta.remove("rows")
        val rows = List(entries.length()) { i ->
            val row = entries.getJSONObject(i)
            val photo = if (row.isNull("photo")) cache[row.getLong("id")] else {
                val data = row.optString("photo").substringAfter("base64,", "")
                if (data.isBlank()) null else runCatching {
                    val bytes = Base64.decode(data, Base64.DEFAULT)
                    BitmapFactory.decodeByteArray(bytes,0,bytes.size)
                }.getOrNull()
            }
            row.remove("photo")
            AnalysisRow(row,photo)
        }
        AnalysisData(meta, rows)
    }
