#include <algorithm>
#include <functional>
#include <initializer_list>
#include <stdexcept>
#include <vector>

namespace linear {

class ShapeError : public std::runtime_error {
public:
    explicit ShapeError(const std::string &what) : std::runtime_error(what) {}
};

struct Shape {
    std::size_t rows;
    std::size_t columns;

    bool operator==(const Shape &other) const = default;
};

enum class Axis : unsigned char { Row, Column };

template <typename T, std::size_t Alignment = 64>
class Matrix final {
public:
    using value_type = T;

    Matrix(std::size_t rows, std::size_t columns, T fill = T{});
    Matrix(std::initializer_list<std::initializer_list<T>> rows);
    ~Matrix() = default;

    Shape shape() const noexcept { return shape_; }

    T &operator()(std::size_t row, std::size_t column) {
        return values_[row * shape_.columns + column];
    }

    Matrix operator*(const Matrix &other) const;

    template <typename F>
    auto map(F &&function) const -> Matrix<decltype(function(T{}))> {
        Matrix<decltype(function(T{}))> result(shape_.rows, shape_.columns);
        std::transform(values_.begin(), values_.end(), result.begin(), function);
        return result;
    }

    std::function<T(std::size_t, std::size_t)> reader() const;

private:
    Shape shape_{0, 0};
    std::vector<T> values_;
};

template <typename T, std::size_t Alignment>
Matrix<T, Alignment>::Matrix(std::size_t rows, std::size_t columns, T fill)
    : shape_{rows, columns}, values_(rows * columns, fill)
{
    if (rows == 0 || columns == 0) {
        throw ShapeError("a matrix needs at least one cell: }");
    }
}

template <typename T, std::size_t Alignment>
Matrix<T, Alignment> Matrix<T, Alignment>::operator*(const Matrix &other) const
{
    if (shape_.columns != other.shape_.rows) {
        throw ShapeError("shapes do not match");
    }
    Matrix result(shape_.rows, other.shape_.columns);
    for (std::size_t row = 0; row < shape_.rows; ++row) {
        for (std::size_t column = 0; column < other.shape_.columns; ++column) {
            T sum{};
            for (std::size_t i = 0; i < shape_.columns; ++i) {
                sum += values_[row * shape_.columns + i] * other.values_[i * other.shape_.columns + column];
            }
            result(row, column) = sum;
        }
    }
    return result;
}

namespace {

constexpr double kEpsilon = 1e-9;

bool nearly_equal(double a, double b)
{
    return std::abs(a - b) < kEpsilon;
}

} // namespace

double trace(const Matrix<double> &matrix)
{
    double sum = 0;
    for (std::size_t i = 0; i < matrix.shape().rows; ++i) {
        sum += const_cast<Matrix<double> &>(matrix)(i, i);
    }
    return nearly_equal(sum, 0) ? 0 : sum;
}

} // namespace linear
