program sort_test
  implicit none
  integer :: none(0), single(1), ix(7)
  real :: empty(0), unit(1), a(7), expected(7)
  unit=3.0
  call indexx(empty,0,none)
  call shell(0,empty)
  call indexx(unit,1,single)
  call shell(1,unit)
  if(single(1)/=1.or.unit(1)/=3.) error stop
  a=[2.,-7.,2.,0.,19.,-7.,1.]
  expected=[-7.,-7.,0.,1.,2.,2.,19.]
  call indexx(a,7,ix)
  if(any(ix/=[2,6,4,7,1,3,5])) error stop
  if(any(a(ix)/=expected)) error stop
  call shell(7,a)
  if(any(a/=expected)) error stop
end program
