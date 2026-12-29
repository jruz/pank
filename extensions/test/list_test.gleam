import pank/list

pub fn map_and_filter_preserve_order_test() {
  let items = [3, 1, 2, 3]
  let selected = list.filter(items, fn(n) { n > 1 })
  assert selected == [3, 2, 3]
  assert list.map(items, fn(n) { n == 3 }) == [True, False, False, True]
  assert list.length(selected) == 3
}

pub fn append_preserves_both_lists_test() {
  assert list.append([1, 2], [3, 4]) == [1, 2, 3, 4]
  assert list.append([], [1]) == [1]
  assert list.reverse([1, 2, 3]) == [3, 2, 1]
}

pub fn take_bounds_test() {
  assert list.take([1, 2], -1) == []
  assert list.take([1, 2], 0) == []
  assert list.take([1, 2], 1) == [1]
  assert list.take([1, 2], 3) == [1, 2]
}
