import { Controller, Get } from '@nestjs/common';

export interface User {
  readonly id: string;
  email?: string;
  roles: Role[];
}

export type Page = { items: User[]; next: string | null };

/**
 * Users over HTTP.
 */
@Controller('users')
@UseGuards(AuthGuard)
export class UsersController {
  private readonly secret = 'hunter2';
  @Input() label: string = 'x';

  constructor(private readonly users: UsersService) {}

  /**
   * One user.
   */
  @Get(':id')
  @UseGuards(AuthGuard)
  async findOne(@Param('id') id: string): Promise<User> {
    return this.users.findOne(id);
  }

  @Post()
  @HttpCode(204)
  create(@Body() dto: CreateUserDto) {
    return this.users.create(dto);
  }
}

@Injectable()
export class UsersService {
  @Patch(':id') update(id: string) {}
}

enum Role { Admin = 'hunter2', Guest = 'guest' }
