package com.example.tasks

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map
import java.time.Instant

const val PAGE_SIZE = 50
typealias TaskFilter = (Task) -> Boolean

/** One thing to do. fun notAFunction() {} */
data class Task(
    val id: Long,
    val title: String,
    val due: Instant? = null,
    val done: Boolean = false,
)

enum class Priority(val weight: Int) {
    LOW(1),
    HIGH(10);

    fun isUrgent(): Boolean = weight >= HIGH.weight
}

sealed interface TaskResult {
    data class Success(val task: Task) : TaskResult
    data object NotFound : TaskResult
    data class Failure(val reason: String) : TaskResult
}

interface TaskDao {
    fun observeAll(): Flow<List<Task>>
    suspend fun find(id: Long): Task?
    suspend fun upsert(task: Task): Long
}

class TaskRepository(
    private val dao: TaskDao,
    private val clock: () -> Instant = Instant::now,
) {
    private val cache = mutableMapOf<Long, Task>()

    val overdue: Flow<List<Task>>
        get() = dao.observeAll().map { tasks ->
            tasks.filter { it.isOverdue(clock()) }
        }

    init {
        require(PAGE_SIZE > 0) { "a page needs at least one task }" }
    }

    constructor(dao: TaskDao, fixed: Instant) : this(dao, { fixed })

    fun page(filter: TaskFilter = { true }): Flow<List<Task>> =
        dao.observeAll()
            .map { tasks -> tasks.filter(filter).take(PAGE_SIZE) }

    @Throws(IllegalStateException::class)
    suspend fun complete(id: Long): TaskResult {
        val task = cache[id] ?: dao.find(id) ?: return TaskResult.NotFound
        fun finished(source: Task): Task = source.copy(done = true)
        val updated = finished(task)
        cache[id] = updated
        return when (dao.upsert(updated)) {
            0L -> TaskResult.Failure("task ${task.id} was not saved }")
            else -> TaskResult.Success(updated)
        }
    }

    inline fun <reified T : TaskResult> List<TaskResult>.only(): List<T> =
        filterIsInstance<T>()

    companion object {
        fun inMemory(): TaskRepository = TaskRepository(InMemoryTaskDao)
    }
}

object InMemoryTaskDao : TaskDao {
    private val tasks = linkedMapOf<Long, Task>()

    override fun observeAll(): Flow<List<Task>> = flowOf(emptyList())
    override suspend fun find(id: Long): Task? = tasks[id]
    override suspend fun upsert(task: Task): Long {
        tasks[task.id] = task
        return task.id
    }
}

fun Task.isOverdue(now: Instant): Boolean {
    return !done && due != null && due < now
}
